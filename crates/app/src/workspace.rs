mod cutting;
mod listening;
mod settings;
mod updates;
mod voices;
mod youtube;

use crate::{diagrams::Diagrams, theme};
use anyhow::Context as _;
use ars_core::{
    Event, Language, Mode, Setup,
    audio::{Recording, Reprocessing},
    draft::{Draft, append_background},
    llm::{self, Provider},
    media::Source,
    models::{self, Progress},
    project::{self, Project, Stage},
    settings::Settings,
    speech::Engine,
    voices::Heard,
};
use ars_mcp::{Client, Kind, Link, Live};
use gpui_kit::{
    component::{
        ActiveTheme as _, Disableable as _, Icon, IconName, Selectable as _, Sizable as _,
        TitleBar,
        button::{Button, ButtonVariants as _},
        input::{InputEvent, Textarea, TextareaState},
        menu::{DropdownMenu as _, PopupMenuItem},
        switch::Switch,
    },
    prelude::FluentBuilder as _,
    *,
};
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

actions!(
    ars,
    [
        ToggleRecording,
        RecordCall,
        Polish,
        Reprocess,
        Import,
        NewProject,
        ToggleSidebar,
        TogglePlayback,
        ListenAgain,
        CutAudio
    ]
);

const BARS: usize = 36;
const PAGE_WIDTH: Pixels = px(720.);

pub fn bind_keys(cx: &mut App) {
    #[cfg(target_os = "macos")]
    let [
        record,
        call,
        polish,
        redo,
        import,
        new,
        sidebar,
        play,
        again,
        cut,
    ] = [
        "cmd-r",
        "cmd-shift-m",
        "cmd-l",
        "cmd-shift-r",
        "cmd-o",
        "cmd-n",
        "cmd-b",
        "cmd-p",
        "cmd-shift-p",
        "cmd-shift-e",
    ];
    #[cfg(not(target_os = "macos"))]
    let [
        record,
        call,
        polish,
        redo,
        import,
        new,
        sidebar,
        play,
        again,
        cut,
    ] = [
        "ctrl-r",
        "ctrl-m",
        "ctrl-l",
        "ctrl-shift-r",
        "ctrl-o",
        "ctrl-n",
        "ctrl-b",
        "ctrl-space",
        "ctrl-shift-space",
        "ctrl-shift-e",
    ];
    cx.bind_keys([
        KeyBinding::new(record, ToggleRecording, None),
        KeyBinding::new(call, RecordCall, None),
        KeyBinding::new(polish, Polish, None),
        KeyBinding::new(redo, Reprocess, None),
        KeyBinding::new(import, Import, None),
        KeyBinding::new(new, NewProject, None),
        KeyBinding::new(sidebar, ToggleSidebar, None),
        KeyBinding::new(play, TogglePlayback, None),
        KeyBinding::new(again, ListenAgain, None),
        KeyBinding::new(cut, CutAudio, None),
    ]);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Projects,
    Voices,
    /// O que mudou nas versões do app.
    News,
    Diagrams,
    Settings,
}

enum Phase {
    /// Preparando o modelo de fala.
    Loading(Option<Progress>),
    /// O modelo não carregou; dá para ler e lapidar, mas não gravar.
    Unavailable,
    Ready,
    Recording {
        recording: Recording,
        started: Instant,
    },
    /// Microfone fechado, transcrevendo o que falta.
    Finishing,
    Reprocessing(Redo),
}

/// Transcrição sendo refeita, ou áudio sendo importado. O projeto só muda se terminar bem.
struct Redo {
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
    /// Cancelada ou com erro: o texto atual fica como está.
    abandoned: bool,
}

/// Convite para refazer o que já foi gravado com outra configuração.
struct Offer {
    /// Pasta do projeto a que ele se refere.
    dir: PathBuf,
    text: String,
    action: String,
    setup: Setup,
}

pub struct Workspace {
    root: PathBuf,
    projects: Vec<Project>,
    current: Option<Project>,
    stage: Stage,
    /// Modo e idioma do próximo projeto; um projeto aberto tem os seus.
    new_setup: Setup,
    editor: Entity<TextareaState>,
    unsaved: bool,
    /// O que o app leu ou salvou por último no arquivo aberto.
    on_disk: String,
    save_task: Option<Task<()>>,

    engine: Option<Arc<Engine>>,
    phase: Phase,
    live: Draft,
    live_partial: String,
    live_scroll: ScrollHandle,
    last_live_save: Instant,
    /// "Ao fundo" antes da gravação em andamento, para ela poder recomeçar em outro modo.
    background_before: String,
    levels: VecDeque<f32>,
    /// Preparo do modelo de revisão; `None` quando pronto ou indisponível.
    reviewer: Option<Progress>,
    /// Verdadeiro até a revisão carregar ou falhar.
    reviewer_pending: bool,

    page: Page,
    settings: Settings,
    accounts: settings::Accounts,
    preferences: settings::Preferences,
    voices: voices::Voices,
    updates: updates::Updates,
    listening: listening::Listening,
    cutting: cutting::Cutting,
    link: youtube::LinkField,
    /// Criada na primeira visita, e mantida enquanto o app estiver aberto.
    diagrams: Option<Entity<Diagrams>>,
    /// Quem falou na gravação em andamento; só é guardado se ela terminar bem.
    heard: Vec<Heard>,
    /// Pasta do projeto sendo lapidado; o usuário pode abrir outro enquanto espera.
    polishing: Option<PathBuf>,
    /// Botão do MCP e quem está conectado; os processos são dos clientes.
    mcp_on: bool,
    mcp_clients: Vec<Client>,
    /// Cadastrando o app no Claude e no ChatGPT.
    mcp_connecting: bool,
    /// Enquanto existir, os servidores MCP sabem que a janela está aberta.
    _mcp_window: Option<std::fs::File>,
    notice: Option<String>,
    offer: Option<Offer>,
    sidebar_open: bool,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl Workspace {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let editor = cx.new(|cx| TextareaState::new(window, cx).soft_wrap(true));
        let edited = cx.subscribe(&editor, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.schedule_save(cx);
                this.listening.text_changed();
            }
        });
        let selected = cx.observe(&editor, |this, _, cx| this.selection_changed(cx));
        let quitting = cx.on_app_quit(|this, cx| {
            this.flush(cx);
            this.save_preferences(cx);
            async {}
        });
        let activated = cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.refresh(window, cx);
            }
        });
        let (root, notice) = match project::default_root() {
            Ok(root) => (root, None),
            Err(error) => (PathBuf::from("Ars et Labor"), Some(error.to_string())),
        };
        let (settings, notice) = match Settings::load() {
            Ok(settings) => (settings, notice),
            Err(error) => (Settings::default(), Some(format!("{error:#}"))),
        };
        let notice = notice.or_else(updates::Updates::failure);
        let projects = project::list(&root);
        let updates = updates::Updates::new(projects.is_empty());
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let mut this = Self {
            projects,
            root,
            current: None,
            stage: Stage::Transcript,
            new_setup: settings.setup(),
            editor,
            unsaved: false,
            on_disk: String::new(),
            save_task: None,
            engine: None,
            phase: Phase::Loading(None),
            live: Draft::default(),
            live_partial: String::new(),
            live_scroll: ScrollHandle::new(),
            last_live_save: Instant::now(),
            background_before: String::new(),
            levels: VecDeque::from(vec![0.0; BARS]),
            reviewer: None,
            reviewer_pending: false,
            page: updates.first_page(),
            updates,
            accounts: settings::Accounts::new(window, cx),
            preferences: settings::Preferences::new(&settings, window, cx),
            settings,
            voices: voices::Voices::new(window, cx),
            listening: listening::Listening::new(window, cx),
            cutting: cutting::Cutting::new(window, cx),
            link: youtube::LinkField::new(window, cx),
            diagrams: None,
            heard: Vec::new(),
            polishing: None,
            mcp_on: false,
            mcp_clients: Vec::new(),
            mcp_connecting: false,
            _mcp_window: None,
            notice,
            offer: None,
            sidebar_open: true,
            focus,
            _subscriptions: vec![edited, selected, quitting, activated],
        };
        let held = Link::open().and_then(|link| link.hold_window());
        this._mcp_window = this.report(held.context("o MCP não vai funcionar"), cx);
        this.reload_voices(cx);
        this.load_engine(cx);
        this.watch_mcp(window, cx);
        this.watch_updates(cx);
        this
    }

    fn load_engine(&mut self, cx: &mut Context<Self>) {
        self.phase = Phase::Loading(None);
        let (tx, rx) = async_channel::unbounded();
        let work = cx.background_spawn(async move {
            let paths = models::ensure(&models::default_dir()?, |p| {
                let _ = tx.try_send(p);
            })?;
            Engine::load(&paths)
        });
        cx.spawn(async move |this, cx| {
            while let Ok(progress) = rx.recv().await {
                let _ = this.update(cx, |this, cx| {
                    this.phase = Phase::Loading(Some(progress));
                    cx.notify();
                });
            }
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(engine) => {
                        this.engine = Some(Arc::new(engine));
                        this.phase = Phase::Ready;
                        this.load_reviewer(cx);
                    }
                    Err(error) => {
                        this.phase = Phase::Unavailable;
                        this.notice = Some(format!("{error:#}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Em segundo plano: dá para gravar enquanto o modelo de revisão baixa e carrega.
    fn load_reviewer(&mut self, cx: &mut Context<Self>) {
        let Some(engine) = self.engine.clone() else {
            return;
        };
        self.reviewer_pending = true;
        let (tx, rx) = async_channel::unbounded();
        let work = cx.background_spawn(async move {
            let dir = models::ensure_reviewer(&models::default_dir()?, |p| {
                let _ = tx.try_send(p);
            })?;
            engine.load_reviewer(&dir)
        });
        cx.spawn(async move |this, cx| {
            while let Ok(progress) = rx.recv().await {
                let _ = this.update(cx, |this, cx| {
                    this.reviewer = Some(progress);
                    cx.notify();
                });
            }
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.reviewer = None;
                this.reviewer_pending = false;
                this.report(result.context("a revisão está desligada"), cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn save_live(&mut self, project: &Project, text: &str, cx: &mut Context<Self>) {
        if matches!(self.phase, Phase::Reprocessing(_)) {
            return;
        }
        self.last_live_save = Instant::now();
        let saved = project.write(Stage::Transcript, text);
        self.report(saved, cx);
    }

    fn is_live(&self) -> bool {
        matches!(
            self.phase,
            Phase::Recording { .. } | Phase::Finishing | Phase::Reprocessing(_)
        )
    }

    /// Há algo em andamento, por aqui ou por um cliente MCP, que não pode ser interrompido.
    fn is_working(&self) -> bool {
        self.is_live()
            || self.polishing.is_some()
            || self.voices.is_scanning()
            || self.mcp_clients.iter().any(|c| c.live.is_some())
    }

    // --- Salvamento -------------------------------------------------------------------------

    fn schedule_save(&mut self, cx: &mut Context<Self>) {
        self.unsaved = true;
        self.save_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(500))
                .await;
            let _ = this.update(cx, |this, cx| this.flush(cx));
        }));
    }

    fn flush(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.unsaved)
            && let Some(project) = &self.current
        {
            let text = self.editor.read(cx).value().to_string();
            let result = project.read(self.stage).and_then(|current| {
                if current == self.on_disk {
                    project.write(self.stage, &text)
                } else {
                    // Mudou por fora, como pelo servidor MCP: guarda aquela versão antes.
                    project.replace(self.stage, &text)
                }
            });
            if self.report(result, cx).is_some() {
                self.on_disk = text;
            }
        }
    }

    /// Mostra o que mudou em disco enquanto a janela estava em segundo plano.
    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync(project::list(&self.root), window, cx);
    }

    /// `projects` é o que está em disco agora.
    fn sync(&mut self, projects: Vec<Project>, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_live() {
            return;
        }
        self.projects = projects;
        self.reload_voices(cx);
        cx.notify(); // as abas dependem dos arquivos, não só da lista
        if let Some(dir) = self.current.as_ref().map(|p| p.dir())
            && let Some(project) = self.projects.iter().find(|p| p.dir() == dir).cloned()
        {
            let changed = project
                .read(self.stage)
                .is_ok_and(|text| text != self.on_disk);
            self.current = Some(project.clone());
            // Durante uma transcrição de fora, a página mostra o texto dela, não o editor.
            if changed && !self.unsaved && self.watching().is_none() {
                self.show(Some(project), self.stage, window, cx);
            }
        }
    }

    fn report<T>(&mut self, result: anyhow::Result<T>, cx: &mut Context<Self>) -> Option<T> {
        result
            .map_err(|error| {
                self.notice = Some(format!("{error:#}"));
                cx.notify();
            })
            .ok()
    }

    // --- Projetos ---------------------------------------------------------------------------

    fn show(
        &mut self,
        project: Option<Project>,
        stage: Stage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.flush(cx);
        let text = match &project {
            Some(project) => match project.read(stage) {
                Ok(text) => text,
                // Sem abrir: um editor vazio aqui acabaria sobrescrevendo o arquivo.
                Err(error) => {
                    self.notice = Some(format!("{error:#}"));
                    cx.notify();
                    return;
                }
            },
            None => String::new(),
        };
        self.current = project;
        self.stage = stage;
        self.on_disk = text.clone();
        self.editor
            .update(cx, |editor, cx| editor.set_value(text, window, cx));
        self.sync_listening(window, cx);
        self.ask_about_voices(window, cx);
        cx.notify();
    }

    fn open(&mut self, project: Project, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_live() {
            // Volta de outra tela para a gravação em andamento.
            if self
                .current
                .as_ref()
                .is_some_and(|p| p.dir() == project.dir())
            {
                self.page = Page::Projects;
                cx.notify();
            }
            return;
        }
        self.notice = None;
        self.page = Page::Projects;
        let id = project.id();
        let transcribing = self.remote(&id).is_some_and(|(_, l)| is_speech(l.kind));
        let stage = if project.has(Stage::Polished) && !transcribing {
            Stage::Polished
        } else {
            Stage::Transcript
        };
        self.show(Some(project), stage, window, cx);
    }

    fn new_project(&mut self, _: &NewProject, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_live() {
            self.notice = None;
            self.page = Page::Projects;
            self.show(None, Stage::Transcript, window, cx);
            self.focus.focus(window, cx);
        }
    }

    /// Atualiza a cópia em disco, na lista e a aberta.
    fn update_project(
        &mut self,
        dir: &std::path::Path,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Project) -> anyhow::Result<()>,
    ) {
        let Some(project) = self.projects.iter_mut().find(|p| p.dir() == dir) else {
            return;
        };
        let result = change(project);
        let project = project.clone();
        if self.current.as_ref().is_some_and(|c| c.dir() == dir) {
            self.current = Some(project);
        }
        self.report(result, cx);
        cx.notify();
    }

    fn setup(&self) -> Setup {
        self.current.as_ref().map_or(self.new_setup, Project::setup)
    }

    /// `label` é o que acabou de ser escolhido.
    fn set_setup(&mut self, setup: Setup, label: &str, cx: &mut Context<Self>) {
        if setup == self.setup() {
            return;
        }
        if let Phase::Recording { recording, .. } = &self.phase {
            // O modo pode ser corrigido sem parar: a gravação é ouvida de novo desde o começo.
            if let Some(project) = self.current.clone()
                && setup.language == project.setup().language
            {
                recording.switch(setup.mode);
                self.update_project(project.dir(), cx, |p| p.set_setup(setup));
            }
            return;
        }
        if self.is_busy() {
            return;
        }
        self.notice = None;
        self.offer = None;
        match self.current.clone() {
            Some(project) => {
                self.update_project(project.dir(), cx, |p| p.set_setup(setup));
                if self.notice.is_none() && !project.audios().is_empty() {
                    self.offer = Some(Offer {
                        dir: project.dir().to_path_buf(),
                        text: format!(
                            "{label} vale para o que vier agora. E o que já foi gravado?"
                        ),
                        action: match setup.mode == project.mode() {
                            true => format!("Refazer em {}", label.to_lowercase()),
                            false => format!("Refazer como {}", label.to_lowercase()),
                        },
                        setup,
                    });
                }
            }
            None => self.new_setup = setup,
        }
        cx.notify();
    }

    /// Aceita o convite na tela: troca a configuração, se preciso, e refaz a transcrição.
    fn accept_offer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_reprocess() {
            return;
        }
        let Some(offer) = self.offer.take() else {
            return;
        };
        if self.current.as_ref().is_some_and(|p| p.dir() == offer.dir) {
            self.notice = None;
            self.update_project(&offer.dir, cx, |p| p.set_setup(offer.setup));
            if self.notice.is_none() {
                self.reprocess(&Reprocess, window, cx);
            }
        }
    }

    // --- Gravação ---------------------------------------------------------------------------

    fn toggle_recording(
        &mut self,
        _: &ToggleRecording,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.watching().is_some() {
            return;
        }
        match std::mem::replace(&mut self.phase, Phase::Finishing) {
            Phase::Recording { recording, .. } => recording.stop(),
            Phase::Ready => {
                self.phase = Phase::Ready;
                let started = self.start_recording(false, window, cx);
                self.report(started, cx);
            }
            Phase::Unavailable => self.load_engine(cx),
            Phase::Reprocessing(mut redo) => {
                redo.job.cancel();
                redo.abandoned = true;
                self.phase = Phase::Reprocessing(redo);
            }
            other => self.phase = other,
        }
        cx.notify();
    }

    /// Grava o microfone e o som do computador. É sempre um projeto novo: a conversa começa sem
    /// depender do que está aberto na tela.
    fn record_call(&mut self, _: &RecordCall, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.phase, Phase::Ready) && self.watching().is_none() {
            let started = self.start_recording(true, window, cx);
            self.report(started, cx);
            cx.notify();
        }
    }

    fn start_recording(
        &mut self,
        call: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        let Some(engine) = self.engine.clone() else {
            return Ok(());
        };
        self.notice = None;
        self.flush(cx);
        let project = match &self.current {
            Some(project) if !call => project.clone(),
            None if !call => Project::create(&self.root, self.new_setup)?,
            _ => {
                let language = self.setup().language;
                let mode = Mode::Meeting;
                Project::create(&self.root, Setup { mode, language })?
            }
        };
        let text = project.read(Stage::Transcript)?;
        self.background_before = project.read(Stage::Background)?;

        let (tx, rx) = async_channel::unbounded();
        let sink = Arc::new(move |event| drop(tx.try_send(event)));
        let start = match call {
            true => Recording::start_call,
            false => Recording::start,
        };
        let recording = match start(project.next_audio(), project.setup(), engine, sink) {
            Ok(recording) => recording,
            Err(error) => {
                project.remove_if_empty();
                return Err(error);
            }
        };
        if call || self.current.is_none() {
            self.projects.insert(0, project.clone());
        }
        self.show(Some(project), Stage::Transcript, window, cx);
        self.phase = Phase::Recording {
            recording,
            started: Instant::now(),
        };
        self.follow(rx, text, window, cx);
        Ok(())
    }

    /// Mostra o texto chegando, a partir de `base`.
    fn follow(
        &mut self,
        rx: async_channel::Receiver<Event>,
        base: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.page = Page::Projects;
        self.stop_listening(window, cx);
        self.heard.clear();
        self.offer = None;
        self.live = Draft::new(base);
        self.live_partial.clear();
        self.live_scroll.scroll_to_bottom();
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(event) = rx.recv().await {
                if this
                    .update_in(cx, |this, window, cx| this.on_event(event, window, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    /// Só com a revisão pronta: sem ela, o resultado poderia ser pior que o atual.
    fn can_reprocess(&self) -> bool {
        matches!(self.phase, Phase::Ready)
            && self.watching().is_none()
            && !self.is_polishing()
            && self.engine.as_ref().is_some_and(|e| e.can_review())
            && self
                .current
                .as_ref()
                .is_some_and(|p| !p.audios().is_empty())
    }

    /// Refaz a transcrição a partir do áudio original.
    fn reprocess(&mut self, _: &Reprocess, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_reprocess() {
            return;
        }
        let (Some(engine), Some(project)) = (self.engine.clone(), self.current.clone()) else {
            return;
        };
        self.notice = None;
        self.flush(cx);
        let (tx, rx) = async_channel::unbounded();
        let sink = Arc::new(move |event| drop(tx.try_send(event)));
        let started = Reprocessing::start(project.audios(), project.setup(), engine, sink);
        let Some(job) = self.report(started, cx) else {
            return;
        };
        self.show(Some(project), Stage::Transcript, window, cx);
        self.phase = Phase::Reprocessing(Redo {
            job,
            import: None,
            fetching: None,
            length: self.current.as_ref().map(Project::seconds),
            background: String::new(),
            done: 0.0,
            abandoned: false,
        });
        self.follow(rx, String::new(), window, cx);
        cx.notify();
    }

    /// Escolhe arquivos de áudio para incorporar ao projeto aberto, ou a um novo.
    fn choose_import(&mut self, _: &Import, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy() {
            return;
        }
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Importar".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(chosen) = chosen.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                if let Some(Some(paths)) = this.report(chosen, cx) {
                    this.import(paths.into_iter().map(Source::File).collect(), window, cx);
                }
            });
        })
        .detach();
    }

    fn can_import(&self) -> bool {
        matches!(self.phase, Phase::Ready) && !self.reviewer_pending
    }

    fn import(&mut self, sources: Vec<Source>, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy() || sources.is_empty() {
            return;
        }
        if !self.can_import() {
            self.notice = Some("Os modelos de fala ainda não estão prontos para importar.".into());
        } else {
            self.notice = None;
            let started = self.start_import(sources, window, cx);
            self.report(started, cx);
        }
        cx.notify();
    }

    fn start_import(
        &mut self,
        sources: Vec<Source>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        let Some(engine) = self.engine.clone() else {
            return Ok(());
        };
        self.flush(cx);
        let project = match &self.current {
            Some(project) => project.clone(),
            None => Project::create(&self.root, self.new_setup)?,
        };
        let text = project.read(Stage::Transcript)?;
        let file = project.import_file();
        let (tx, rx) = async_channel::unbounded();
        let sink = Arc::new(move |event| drop(tx.try_send(event)));
        let job = match Reprocessing::import(sources, &file, project.setup(), engine, sink) {
            Ok(job) => job,
            Err(error) => {
                project.discard_import(&file);
                return Err(error);
            }
        };
        if self.current.is_none() {
            self.projects.insert(0, project.clone());
        }
        self.show(Some(project), Stage::Transcript, window, cx);
        self.phase = Phase::Reprocessing(Redo {
            job,
            import: Some(file),
            fetching: None,
            length: None,
            background: String::new(),
            done: 0.0,
            abandoned: false,
        });
        self.follow(rx, text, window, cx);
        Ok(())
    }

    fn finish_import(
        &mut self,
        redo: Redo,
        file: &std::path::Path,
        seconds: f32,
        project: &Project,
        cx: &mut Context<Self>,
    ) {
        if redo.abandoned {
            self.notice
                .get_or_insert("Importação cancelada. Nada mudou.".into());
            if project.discard_import(file) {
                self.projects.retain(|p| p.dir() != project.dir());
                self.current = None;
            }
            return;
        }
        let text = self.live.text();
        self.update_project(project.dir(), cx, |p| {
            p.commit_import(file, &text, &redo.background, seconds)
        });
        self.remember_voices(project, false, cx);
        if self.live.is_silent() && self.notice.is_none() {
            self.notice = Some("Não ouvi nenhuma fala. O áudio foi salvo mesmo assim.".into());
        }
    }

    fn finish_reprocessing(&mut self, redo: Redo, project: &Project, cx: &mut Context<Self>) {
        let text = self.live.text();
        if redo.abandoned {
            self.notice
                .get_or_insert("Cancelado. A transcrição continua como estava.".into());
        } else if text.is_empty() {
            self.notice = Some("Não ouvi nenhuma fala. A transcrição continua como estava.".into());
        } else {
            let saved = project
                .replace(Stage::Transcript, &text)
                .and_then(|_| project.replace(Stage::Background, &redo.background));
            if self.report(saved, cx).is_some() {
                self.remember_voices(project, true, cx);
                self.notice =
                    Some("Transcrição refeita. A versão anterior está na pasta do projeto.".into());
            }
        }
    }

    fn on_event(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = self.current.clone() else {
            return;
        };
        match event {
            // Numa importação, o áudio passa rápido demais para fazer sentido na tela.
            Event::Level(_) if matches!(self.phase, Phase::Reprocessing(_)) => return,
            Event::Level(level) => {
                self.levels.pop_front();
                self.levels.push_back(level);
            }
            Event::Partial(text) => {
                self.live_partial = text;
                self.live_scroll.scroll_to_bottom();
                // Um bloco pode durar bastante; não deixa muita fala só na memória.
                if self.last_live_save.elapsed() > Duration::from_secs(5) {
                    let text = self.live.text_with(&self.live_partial);
                    self.save_live(&project, &text, cx);
                }
            }
            Event::Final { text, pause } => {
                self.live_partial.clear();
                self.live.push(text, pause);
                self.live_scroll.scroll_to_bottom();
                let text = self.live.text();
                self.save_live(&project, &text, cx);
            }
            Event::Reviewed { block, text } => {
                self.live.review(block, text);
                let text = self.live.text();
                self.save_live(&project, &text, cx);
            }
            Event::Background { text, at } => {
                if let Phase::Reprocessing(redo) = &mut self.phase {
                    append_background(&mut redo.background, &text, at);
                } else {
                    let saved = project.read(Stage::Background).and_then(|mut all| {
                        append_background(&mut all, &text, at);
                        project.write(Stage::Background, &all)
                    });
                    self.report(saved, cx);
                }
            }
            Event::Processed(seconds) => {
                if let Phase::Reprocessing(redo) = &mut self.phase
                    && let Some(length) = redo.length
                {
                    redo.done = (seconds / length.max(1.0)).min(1.0);
                }
            }
            Event::Fetching(done) => {
                if let Phase::Reprocessing(redo) = &mut self.phase {
                    redo.fetching = done;
                }
            }
            Event::Length(seconds) => {
                if let Phase::Reprocessing(redo) = &mut self.phase {
                    redo.length = Some(seconds);
                }
            }
            Event::Restarted => {
                self.live.restart();
                self.live_partial.clear();
                let restored = project.restore(Stage::Background, &self.background_before);
                self.report(restored, cx);
            }
            Event::Conversation(text) => {
                self.live.replace_all(text);
                let text = self.live.text();
                self.save_live(&project, &text, cx);
            }
            Event::Voices(heard) => self.heard = heard,
            Event::Error(error) => {
                self.notice = Some(error);
                match &mut self.phase {
                    Phase::Reprocessing(redo) => {
                        redo.job.cancel();
                        redo.abandoned = true;
                    }
                    phase => *phase = Phase::Finishing, // descarta a captura
                }
            }
            Event::Done { seconds } => {
                let phase = std::mem::replace(&mut self.phase, Phase::Ready);
                self.live_partial.clear();
                self.levels.iter_mut().for_each(|l| *l = 0.0);
                if let Phase::Reprocessing(mut redo) = phase {
                    if let Some(file) = redo.import.take() {
                        self.finish_import(redo, &file, seconds, &project, cx);
                        let project = self.current.clone();
                        self.show(project, Stage::Transcript, window, cx);
                        return;
                    }
                    self.finish_reprocessing(redo, &project, cx);
                    self.show(Some(project), Stage::Transcript, window, cx);
                    return;
                }
                // Um aviso aqui é de erro na gravação; lapidar o apagaria da tela.
                let failed = self.notice.is_some();
                self.update_project(project.dir(), cx, |p| p.add_seconds(seconds));
                if project.mode() == Mode::Dictation && self.heard.len() > 1 {
                    self.offer = Some(Offer {
                        dir: project.dir().to_path_buf(),
                        text: "Parece que mais de uma pessoa falou. Era uma conversa?".into(),
                        action: "Refazer como conversa".into(),
                        setup: Setup {
                            mode: Mode::Meeting,
                            ..project.setup()
                        },
                    });
                }
                self.remember_voices(&project, false, cx);
                let text = self.live.text();
                if !text.is_empty() {
                    self.save_live(&project, &text, cx);
                }
                if !project.has_title() && !text.is_empty() {
                    let title = project::title_from(&text);
                    self.update_project(project.dir(), cx, |p| p.set_title(&title));
                }
                if self.live.is_silent() && self.notice.is_none() {
                    self.notice =
                        Some("Não ouvi nenhuma fala. O áudio foi salvo mesmo assim.".into());
                }
                let project = self.current.clone();
                self.show(project, Stage::Transcript, window, cx);
                if self.settings.polish_on_stop && !self.live.is_silent() && !failed {
                    self.polish(&Polish, window, cx);
                }
            }
        }
        cx.notify();
    }

    // --- LLM --------------------------------------------------------------------------------

    fn can_polish(&self, cx: &App) -> bool {
        !self.is_polishing()
            && !self.is_busy()
            && self.current.as_ref().is_some_and(|project| {
                if self.stage == Stage::Transcript {
                    !self.editor.read(cx).value().trim().is_empty()
                } else {
                    project.has(Stage::Transcript)
                }
            })
    }

    /// Lapida a transcrição original, nunca uma versão já lapidada.
    fn polish(&mut self, _: &Polish, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_polish(cx) {
            return;
        }
        self.flush(cx);
        let Some(project) = self.current.clone() else {
            return;
        };
        let Some(transcript) = self.report(project.read(Stage::Transcript), cx) else {
            return;
        };
        let dir = project.dir().to_path_buf();
        let (provider, mode) = (self.settings.provider, project.mode());
        self.notice = None;
        self.polishing = Some(dir.clone());
        let work = cx.background_spawn(async move { llm::polish(provider, mode, &transcript) });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.polishing = None;
                cx.notify();
                let Some(polished) = this.report(result, cx) else {
                    return;
                };
                let is_open = this.current.as_ref().is_some_and(|c| c.dir() == dir);
                if is_open {
                    this.flush(cx); // antes de escrever, para não sobrescrever o resultado
                }
                let saved = project.replace(Stage::Polished, &polished.text);
                if this.report(saved, cx).is_none() {
                    return;
                }
                if let Some(title) = polished.title {
                    this.update_project(&dir, cx, |p| p.set_title(&title));
                }
                if is_open && !this.is_live() {
                    let project = this.current.clone();
                    this.show(project, Stage::Polished, window, cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    // --- MCP --------------------------------------------------------------------------------

    /// Acompanha o botão, as conexões e o que elas fazem, que mudam fora deste processo.
    fn watch_mcp(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(link) = Link::open() else {
            return;
        };
        cx.spawn_in(window, async move |this, cx| {
            const LIST_EVERY: Duration = Duration::from_secs(1);
            let mut listed: Option<Instant> = None;
            loop {
                let Ok((root, before, had)) = this.read_with(cx, |this, _| {
                    let had = this.mcp_clients.clone();
                    (this.root.clone(), this.projects.clone(), had)
                }) else {
                    break;
                };
                let link = link.clone();
                let due = listed.is_none_or(|at| at.elapsed() >= LIST_EVERY);
                let (on, clients, projects) = cx
                    .background_spawn(async move {
                        let clients = link.clients();
                        // Sem ninguém conectado, basta olhar o disco quando a janela ganha foco.
                        let connected = !(clients.is_empty() && had.is_empty());
                        let list = connected && (due || jobs(&clients) != jobs(&had));
                        let projects = list.then(|| project::list(&root));
                        (link.is_on(), clients, projects)
                    })
                    .await;
                if projects.is_some() {
                    listed = Some(Instant::now());
                }
                let working = clients.iter().any(|c| c.live.is_some());
                let updated = this.update_in(cx, |this, window, cx| {
                    // Se a lista mudou por aqui enquanto o disco era lido, fica para a próxima.
                    let projects = projects.filter(|_| this.projects == before);
                    this.on_mcp(on, clients, projects, window, cx);
                });
                if updated.is_err() {
                    break;
                }
                let pause = if working { 200 } else { 1000 };
                cx.background_executor()
                    .timer(Duration::from_millis(pause))
                    .await;
            }
        })
        .detach();
    }

    /// Mostra o que os clientes MCP fazem, abrindo o projeto em que um trabalho começa.
    fn on_mcp(
        &mut self,
        on: bool,
        clients: Vec<Client>,
        projects: Option<Vec<Project>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let old = std::mem::replace(&mut self.mcp_clients, clients);
        if self.mcp_on != on || old != self.mcp_clients {
            self.mcp_on = on;
            cx.notify();
        }
        if let Some(projects) = projects {
            self.sync(projects, window, cx);
        }
        if self.is_live() {
            return;
        }
        let (before, now) = (jobs(&old), jobs(&self.mcp_clients));
        let current = self.current.as_ref().map(Project::id);

        // Terminou no projeto aberto: mostra o resultado que ficou em disco.
        let ended = before
            .iter()
            .find(|job| Some(&job.0) == current.as_ref() && !now.contains(job));
        if let Some((id, speech)) = ended {
            let stage = match speech {
                true => Stage::Transcript,
                false => Stage::Polished,
            };
            match project::find(&self.root, id) {
                Some(project) if project.has(stage) => self.show(Some(project), stage, window, cx),
                Some(project) => self.show(Some(project), Stage::Transcript, window, cx),
                // Uma importação cancelada remove o projeto que só existia para ela.
                None => self.show(None, Stage::Transcript, window, cx),
            }
        }

        if let Some((id, speech)) = now.iter().find(|job| !before.contains(job)) {
            // Não tira a pessoa de outro texto que ela esteja escrevendo.
            let writing = self.page != Page::Projects
                || (window.is_window_active()
                    && self.current.is_some()
                    && self.editor.focus_handle(cx).is_focused(window));
            let is_open = self.current.as_ref().is_some_and(|p| p.id() == *id);
            let follow = if is_open { *speech } else { !writing };
            if follow && let Some(project) = project::find(&self.root, id) {
                self.notice = None;
                self.show(Some(project), Stage::Transcript, window, cx);
            }
        }

        let text = |clients: &[Client], id: &str| {
            let live = clients.iter().filter_map(|c| c.live.as_ref());
            live.filter(|l| l.project == id)
                .map(|l| l.text.len() + l.partial.len())
                .next()
        };
        if let Some(id) = self.current.as_ref().map(Project::id)
            && text(&old, &id) != text(&self.mcp_clients, &id)
        {
            self.live_scroll.scroll_to_bottom();
        }
    }

    /// O que um cliente MCP está fazendo neste projeto.
    fn remote(&self, id: &str) -> Option<(&Client, &Live)> {
        self.mcp_clients.iter().find_map(|client| {
            let live = client.live.as_ref().filter(|live| live.project == id)?;
            Some((client, live))
        })
    }

    /// Transcrição que um cliente MCP faz no projeto aberto: aparece ao vivo, só para leitura.
    fn watching(&self) -> Option<(&Client, &Live)> {
        if self.is_live() {
            return None;
        }
        self.remote(&self.current.as_ref()?.id())
            .filter(|(_, live)| is_speech(live.kind))
    }

    /// O projeto aberto está sendo transcrito, por aqui ou por um cliente MCP.
    fn is_busy(&self) -> bool {
        self.is_live() || self.watching().is_some()
    }

    /// Há uma lapidação daqui, ou de um cliente MCP no projeto aberto.
    fn is_polishing(&self) -> bool {
        let id = self.current.as_ref().map(Project::id);
        self.polishing.is_some()
            || id
                .and_then(|id| self.remote(&id))
                .is_some_and(|(_, live)| live.kind == Kind::Polishing)
    }

    /// Ligar também cadastra o app no Claude e no ChatGPT: um clique basta.
    fn set_mcp(&mut self, on: bool, cx: &mut Context<Self>) {
        let changed = Link::open().and_then(|link| link.set_on(on));
        if self.report(changed, cx).is_none() {
            return;
        }
        self.mcp_on = on;
        self.notice = None;
        cx.notify();
        if !on || self.mcp_connecting {
            return;
        }
        self.mcp_connecting = true;
        let work = cx.background_spawn(async move {
            Provider::WITH_CLI.map(|provider| (provider, provider.connect_mcp()))
        });
        cx.spawn(async move |this, cx| {
            let results = work.await;
            let _ = this.update(cx, |this, cx| {
                this.mcp_connecting = false;
                if this.mcp_on {
                    this.notice = Some(mcp_notice(&results));
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        let text = self.editor.read(cx).value().to_string();
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    // --- Desenho ----------------------------------------------------------------------------

    fn render_title_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        TitleBar::new().child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    Button::new("sidebar")
                        .ghost()
                        .small()
                        .icon(IconName::PanelLeft)
                        .tooltip("Projetos (Ctrl+B)")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.sidebar_open = !this.sidebar_open;
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child("Ars et Labor"),
                )
                .child(self.render_mcp(cx))
                .children(self.render_update(cx)),
        )
    }

    /// Liga e desliga o MCP e mostra quem está conectado.
    fn render_mcp(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let connected = self.mcp_on && !self.mcp_clients.is_empty();
        let status = match self.mcp_clients.as_slice() {
            _ if !self.mcp_on => None,
            [] if self.mcp_connecting => Some("Conectando…".into()),
            [] => Some("Ninguém conectado".into()),
            [client, others @ ..] => {
                let mut text = match &client.doing {
                    Some(doing) => format!("{}: {doing}", client.name),
                    None => format!("{} conectado", client.name),
                };
                if !others.is_empty() {
                    text += &format!(" +{}", others.len());
                }
                Some(text)
            }
        };
        div()
            .flex()
            .items_center()
            .gap_2()
            .ml_4()
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(
                // A barra de título arrasta a janela, e o Windows engoliria o soltar do botão
                // esquerdo. `occlude` tira o interruptor dessa área.
                div().occlude().child(
                    Switch::new("mcp")
                        .small()
                        .label("MCP")
                        .checked(self.mcp_on)
                        .tooltip(if self.mcp_on {
                            "Desligar: o Claude e o ChatGPT deixam de usar o app"
                        } else {
                            "Ligar: o Claude e o ChatGPT passam a poder usar o app"
                        })
                        .on_change(cx.listener(|this, on: &bool, _, cx| this.set_mcp(*on, cx))),
                ),
            )
            .children(status.map(|status| {
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .size(px(7.))
                            .flex_none()
                            .rounded_full()
                            .bg(if connected {
                                theme.primary
                            } else {
                                theme.border
                            }),
                    )
                    .child(status)
            }))
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let live = self.is_live();
        let open_dir = self.current.as_ref().map(|p| p.dir().to_path_buf());
        div()
            .w(px(248.))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.sidebar_border)
            .child(
                div().p_3().child(
                    Button::new("new")
                        .ghost()
                        .w_full()
                        .icon(IconName::Plus)
                        .label("Novo projeto")
                        .disabled(live)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.new_project(&NewProject, window, cx)
                        })),
                ),
            )
            .child(
                div()
                    .id("projects")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_3()
                    .pb_3()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .children(self.projects.iter().enumerate().map(|(i, project)| {
                        let selected = self.page == Page::Projects
                            && open_dir.as_deref() == Some(project.dir());
                        let target = project.clone();
                        let remote = self.remote(&project.id());
                        let subtitle = match remote {
                            Some((client, live)) => {
                                format!("{}: {}", client.name, live.kind.label())
                            }
                            None => project.subtitle(),
                        };
                        div()
                            .id(("project", i))
                            .flex_none()
                            .px_3()
                            .py_2()
                            .rounded(theme.radius)
                            .when(selected, |d| d.bg(theme.accent))
                            .when(live && !selected, |d| d.opacity(0.45))
                            .when(!live, |d| d.cursor_pointer().hover(|s| s.bg(theme.accent)))
                            .child(div().text_sm().truncate().child(project.title().to_owned()))
                            .child(
                                div()
                                    .text_xs()
                                    .truncate()
                                    .text_color(if remote.is_some() {
                                        theme.primary
                                    } else {
                                        theme.muted_foreground
                                    })
                                    .child(subtitle),
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open(target.clone(), window, cx)
                            }))
                    })),
            )
            .child(
                div()
                    .flex_none()
                    .p_3()
                    .border_t_1()
                    .border_color(theme.sidebar_border)
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        Button::new("voices")
                            .ghost()
                            .small()
                            .w_full()
                            .icon(gpui_kit::assets::IconName::Users)
                            .label("Vozes")
                            .selected(self.page == Page::Voices)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_voices(None, window, cx)
                            })),
                    )
                    .child(
                        Button::new("diagrams")
                            .ghost()
                            .small()
                            .w_full()
                            .icon(gpui_kit::assets::IconName::Zap)
                            .label("Diagramas")
                            .selected(self.page == Page::Diagrams)
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.diagrams.is_none() {
                                    let view = cx.new(|cx| Diagrams::new(Vec::new(), None, cx));
                                    this.diagrams = Some(view);
                                }
                                this.page = Page::Diagrams;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("settings")
                            .ghost()
                            .small()
                            .w_full()
                            .icon(gpui_kit::assets::IconName::Settings)
                            .label("Configurações")
                            .selected(self.page == Page::Settings)
                            .on_click(cx.listener(|this, _, _, cx| this.open_settings(cx))),
                    ),
            )
            .children(self.reviewer.map(|progress| {
                let label = match progress {
                    Progress::Downloading(f) => {
                        format!("Baixando o revisor de texto: {:.0}%", f * 100.)
                    }
                    Progress::Unpacking => "Instalando o revisor de texto…".into(),
                };
                div()
                    .p_4()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(label)
            }))
    }

    /// Título, etapas e ações do projeto aberto.
    fn render_header(&self, project: &Project, cx: &mut Context<Self>) -> impl IntoElement {
        let live = self.is_busy();
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .text_2xl()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(project.title().to_owned()),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .children(
                        Stage::ALL
                            .into_iter()
                            .filter(|&s| s == Stage::Transcript || project.has(s))
                            .map(|stage| {
                                Button::new(stage.label())
                                    .ghost()
                                    .small()
                                    .label(stage.label())
                                    .selected(stage == self.stage)
                                    .disabled(live)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let project = this.current.clone();
                                        this.show(project, stage, window, cx);
                                    }))
                            }),
                    )
                    .child(div().flex_1())
                    .when(!project.audios().is_empty(), |d| {
                        d.child(
                            Button::new("reprocess")
                                .ghost()
                                .small()
                                .icon(IconName::RefreshCw)
                                .tooltip("Transcrever de novo a partir do áudio (Ctrl+Shift+R)")
                                .disabled(!self.can_reprocess())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.reprocess(&Reprocess, window, cx)
                                })),
                        )
                    })
                    .child(
                        Button::new("copy")
                            .ghost()
                            .small()
                            .icon(IconName::Copy)
                            .tooltip("Copiar texto")
                            .disabled(live)
                            .on_click(cx.listener(|this, _, _, cx| this.copy(cx))),
                    )
                    .child(
                        Button::new("folder")
                            .ghost()
                            .small()
                            .icon(IconName::FolderOpen)
                            .tooltip("Abrir pasta do projeto")
                            .on_click({
                                let dir = project.dir().to_path_buf();
                                move |_, _, cx| cx.open_with_system(&dir)
                            }),
                    ),
            )
    }

    fn render_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let Some(project) = &self.current else {
            let hint = match self.phase {
                Phase::Loading(Some(_)) => {
                    "Na primeira vez, o modelo de fala é baixado (cerca de 490 MB). Depois, tudo roda no seu computador."
                }
                Phase::Unavailable => {
                    "O modelo de fala não carregou. Clique no microfone para tentar de novo."
                }
                _ => match self.new_setup.mode {
                    Mode::Dictation => {
                        "Grave e pense alto, ou solte arquivos de áudio aqui. A gente arruma depois."
                    }
                    Mode::Meeting => {
                        "Deixe o microfone perto de todos, ou solte a gravação aqui. No fim, as falas saem separadas por pessoa."
                    }
                },
            };
            return div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .px_6()
                .child(
                    div()
                        .text_3xl()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Comece falando"),
                )
                .child(
                    div()
                        .max_w(px(420.))
                        .text_center()
                        .text_color(theme.muted_foreground)
                        .child(hint),
                )
                .into_any_element();
        };

        let watching = self.watching().map(|(_, live)| live);
        let body = if self.is_busy() {
            let (live_text, live_partial) = match watching {
                Some(live) => (live.text.clone(), &live.partial),
                None => (self.live.text(), &self.live_partial),
            };
            let waiting = match (watching.map(|live| live.kind), &self.phase) {
                (Some(Kind::Fetching), _) => "Baixando o áudio do YouTube…",
                (Some(Kind::Importing), _) => "Ouvindo o áudio…",
                (Some(Kind::Reprocessing), _) => "Ouvindo a gravação de novo…",
                (Some(_), _) => "Ouvindo…",
                (None, Phase::Reprocessing(redo)) if redo.fetching.is_some() => {
                    "Baixando o áudio do YouTube…"
                }
                (None, Phase::Reprocessing(redo)) if redo.import.is_some() => "Ouvindo o áudio…",
                (None, Phase::Reprocessing(_)) => "Ouvindo a gravação de novo…",
                _ => "Ouvindo…",
            };
            let mut paragraphs: Vec<&str> = live_text.split("\n\n").collect();
            let last = paragraphs.pop().unwrap_or_default();
            let partial = if last.is_empty() || live_partial.is_empty() {
                live_partial.clone()
            } else {
                format!(" {live_partial}")
            };
            let empty = last.is_empty() && partial.is_empty();
            let range = last.len()..last.len() + partial.len();
            div()
                .id("live")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.live_scroll)
                .text_lg()
                .line_height(relative(1.7))
                .flex()
                .flex_col()
                .gap_4()
                .children(
                    paragraphs
                        .into_iter()
                        .map(|p| div().flex_none().child(p.to_owned())),
                )
                .child(if empty {
                    div()
                        .text_color(theme.muted_foreground)
                        .child(waiting)
                        .into_any_element()
                } else {
                    div()
                        .flex_none()
                        .child(
                            StyledText::new(format!("{last}{partial}")).with_highlights([(
                                range,
                                HighlightStyle::color(theme.muted_foreground),
                            )]),
                        )
                        .into_any_element()
                })
                .into_any_element()
        } else {
            div()
                .flex_1()
                .min_h_0()
                .mx(px(-10.)) // desconta o recuo interno do Textarea e alinha com o título
                .on_scroll(cx.listener(|this, _, _, _| this.listening.stop_following()))
                .capture_any_mouse_down(cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    this.selecting(event.button == MouseButton::Left, cx);
                }))
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| this.selecting(false, cx)),
                )
                .capture_any_mouse_up(cx.listener(|this, event: &MouseUpEvent, window, cx| {
                    this.selecting(false, cx);
                    if event.button == MouseButton::Left {
                        // Depois que o editor puser o cursor no lugar.
                        cx.defer_in(window, Self::listen_from_cursor);
                    }
                }))
                .child(
                    Textarea::new(&self.editor)
                        .appearance(false)
                        .bordered(false)
                        .h(relative(1.))
                        .text_lg()
                        .line_height(relative(1.7))
                        .context_menu(self.text_menu()),
                )
                .children(self.render_cut(cx))
                .into_any_element()
        };

        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .max_w(PAGE_WIDTH)
            .mx_auto()
            .px_6()
            .pt_6()
            .flex()
            .flex_col()
            .gap_5()
            .child(self.render_header(project, cx))
            .when(!self.is_busy(), |d| {
                d.child(self.render_recognized(project, cx))
                    .children(self.render_player(project, cx))
            })
            .child(body)
            .into_any_element()
    }

    fn render_notice(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let theme = cx.theme().clone();
        self.notice.clone().map(|notice| {
            div()
                .max_w(PAGE_WIDTH)
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .py_2()
                .rounded(theme.radius)
                .bg(theme.muted)
                .text_sm()
                .child(div().min_w_0().child(notice))
                .child(
                    Button::new("dismiss")
                        .ghost()
                        .xsmall()
                        .icon(IconName::Close)
                        .tooltip("Fechar aviso")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.notice = None;
                            cx.notify();
                        })),
                )
        })
    }

    fn render_offer(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let theme = cx.theme().clone();
        let current = self.current.as_ref()?;
        let offer = self.offer.as_ref().filter(|o| o.dir == current.dir())?;
        let ready = self.can_reprocess();
        Some(
            div()
                .max_w(PAGE_WIDTH)
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .py_2()
                .rounded(theme.radius)
                .bg(theme.muted)
                .text_sm()
                .child(div().min_w_0().child(offer.text.clone()))
                .child(
                    Button::new("accept-offer")
                        .primary()
                        .xsmall()
                        .label(offer.action.clone())
                        .tooltip(if ready {
                            "Ouve o áudio de novo. O texto atual fica guardado na pasta do projeto"
                        } else {
                            "Disponível quando o modelo de revisão e a lapidação terminarem"
                        })
                        .disabled(!ready)
                        .on_click(cx.listener(|this, _, window, cx| this.accept_offer(window, cx))),
                )
                .child(
                    Button::new("dismiss-offer")
                        .ghost()
                        .xsmall()
                        .icon(IconName::Close)
                        .tooltip("Deixar como está")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.offer = None;
                            cx.notify();
                        })),
                ),
        )
    }

    /// Durante a gravação, diz que o modo ainda pode mudar: é comum gravar sem escolher um.
    fn render_mode_hint(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let Phase::Recording { .. } = self.phase else {
            return None;
        };
        let hint = match self.setup().mode {
            Mode::Dictation => "É uma conversa? Clique em Conversa, sem parar de gravar.",
            Mode::Meeting => "As falas saem separadas por pessoa quando você parar.",
        };
        Some(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(hint),
        )
    }

    fn render_provider(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let current = self.settings.provider;
        let workspace = cx.entity().downgrade();
        Button::new("provider")
            .ghost()
            .small()
            .label(current.label())
            .tooltip("LLM usada para lapidar")
            .dropdown_caret(true)
            .dropdown_menu_with_anchor(Anchor::BottomLeft, move |menu, _, _| {
                Provider::ALL.into_iter().fold(menu, |menu, provider| {
                    let workspace = workspace.clone();
                    menu.item(
                        PopupMenuItem::new(provider.label())
                            .checked(provider == current)
                            .on_click(move |_, _, cx| {
                                let _ = workspace.update(cx, |this, cx| {
                                    this.edit_settings(cx, |s| s.provider = provider)
                                });
                            }),
                    )
                })
            })
    }

    fn render_wave(&self, cx: &App) -> impl IntoElement {
        let watching = self.watching().map(|(_, live)| live);
        let recording = match watching {
            Some(live) => live.kind == Kind::Recording,
            None => matches!(self.phase, Phase::Recording { .. }),
        };
        let levels: Vec<f32> = match watching {
            Some(live) => {
                let missing = BARS.saturating_sub(live.levels.len());
                let levels = live.levels.iter().copied();
                std::iter::repeat_n(0.0, missing).chain(levels).collect()
            }
            None => self.levels.iter().copied().collect(),
        };
        let color = if recording {
            theme::recording()
        } else {
            cx.theme().border
        };
        div().flex().items_center().gap(px(2.)).h(px(32.)).children(
            levels.into_iter().enumerate().map(|(i, level)| {
                // Mais apagado à esquerda: o som "escorre" para o passado.
                let age = 0.25 + 0.75 * i as f32 / BARS as f32;
                div()
                    .w(px(2.5))
                    .h(px(3. + 29. * level.powf(1.8)))
                    .rounded_full()
                    .bg(color.opacity(age))
            }),
        )
    }

    fn render_modes(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let locked = self.is_busy() && !matches!(self.phase, Phase::Recording { .. });
        let setup = self.setup();
        div()
            .flex()
            .items_center()
            .gap_1()
            .children(Mode::ALL.map(|mode| {
                Button::new(mode.label())
                    .ghost()
                    .small()
                    .label(mode.label())
                    .tooltip(match mode {
                        Mode::Dictation => "Você fala com o app; conversas ao longe ficam de fora",
                        Mode::Meeting => "Várias pessoas conversando, separadas no fim",
                    })
                    .selected(mode == setup.mode)
                    .disabled(locked)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let setup = Setup {
                            mode,
                            ..this.setup()
                        };
                        this.set_setup(setup, mode.label(), cx)
                    }))
            }))
            .child(self.render_language(cx))
    }

    fn render_language(&self, cx: &mut Context<Self>) -> AnyElement {
        let current = self.setup().language;
        let button = Button::new("language")
            .ghost()
            .small()
            .label(current.label())
            .tooltip("Idioma predominante da fala");
        if self.is_busy() {
            return button.disabled(true).into_any_element();
        }
        let workspace = cx.entity().downgrade();
        button
            .dropdown_caret(true)
            .dropdown_menu_with_anchor(Anchor::BottomLeft, move |menu, _, _| {
                Language::ALL.into_iter().fold(menu, |menu, language| {
                    let workspace = workspace.clone();
                    menu.item(
                        PopupMenuItem::new(language.label())
                            .checked(language == current)
                            .on_click(move |_, _, cx| {
                                let _ = workspace.update(cx, |this, cx| {
                                    let setup = Setup {
                                        language,
                                        ..this.setup()
                                    };
                                    this.set_setup(setup, language.label(), cx)
                                });
                            }),
                    )
                })
            })
            .into_any_element()
    }

    fn render_dock(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let (icon, tooltip, enabled) = match self.phase {
            Phase::Loading(_) => (IconName::Mic, "Preparando o modelo de fala", false),
            Phase::Unavailable => (
                IconName::RefreshCw,
                "Tentar carregar o modelo de novo",
                true,
            ),
            Phase::Ready => (IconName::Mic, "Gravar (Ctrl+R)", true),
            Phase::Recording { .. } => (IconName::Square, "Parar (Ctrl+R)", true),
            Phase::Finishing => (IconName::Mic, "Revisando a transcrição", false),
            Phase::Reprocessing(ref redo) => (
                IconName::Square,
                "Cancelar e manter o texto atual (Ctrl+R)",
                !redo.abandoned,
            ),
        };
        let recording = matches!(self.phase, Phase::Recording { .. });
        let status = match &self.phase {
            Phase::Loading(Some(Progress::Downloading(f))) => format!("Baixando {:.0}%", f * 100.),
            Phase::Loading(Some(Progress::Unpacking)) => "Descompactando…".into(),
            Phase::Loading(None) => "Preparando…".into(),
            Phase::Unavailable => "Sem modelo".into(),
            Phase::Ready if self.current.is_some() => "Continuar".into(),
            Phase::Ready => "Gravar".into(),
            Phase::Recording { started, .. } => {
                let s = started.elapsed().as_secs();
                format!("{:02}:{:02}", s / 60, s % 60)
            }
            Phase::Finishing => "Revisando…".into(),
            Phase::Reprocessing(redo) if redo.abandoned => "Cancelando…".into(),
            Phase::Reprocessing(redo) => {
                let (doing, done) = match redo.fetching {
                    Some(done) => ("Baixando", done),
                    None if redo.import.is_some() => ("Importando", redo.done),
                    None => ("Refazendo", redo.done),
                };
                format!("{doing} {:.0}%", done * 100.)
            }
        };
        // O microfone é do cliente MCP; daqui, dá para acompanhar.
        let (tooltip, enabled, recording, status) = match self.watching() {
            None => (SharedString::from(tooltip), enabled, recording, status),
            Some((client, live)) => (
                format!("{}: {}", client.name, live.kind.label()).into(),
                false,
                live.kind == Kind::Recording,
                match live.kind {
                    Kind::Recording => {
                        format!("{:02}:{:02}", live.seconds / 60, live.seconds % 60)
                    }
                    Kind::Fetching => format!("Baixando {:.0}%", live.done * 100.),
                    Kind::Importing => format!("Importando {:.0}%", live.done * 100.),
                    Kind::Reprocessing => format!("Refazendo {:.0}%", live.done * 100.),
                    Kind::Finishing | Kind::Polishing => "Revisando…".into(),
                },
            ),
        };
        let button_color = if recording {
            theme::recording()
        } else {
            theme.primary
        };
        let working = self.is_polishing();

        div()
            .flex_none()
            .flex()
            .flex_col()
            .items_center()
            .gap_3()
            .px_4()
            .pt_4()
            .pb_6()
            .children(self.render_notice(cx))
            .children(self.render_offer(cx))
            .child(self.render_modes(cx))
            .children(self.render_mode_hint(cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_4()
                    .p_2()
                    .pr_4()
                    .rounded_full()
                    .bg(theme.popover)
                    .border_1()
                    .border_color(theme.border)
                    .shadow_md()
                    .child(
                        div()
                            .id("record")
                            .size(px(44.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .bg(button_color)
                            .text_color(theme.primary_foreground)
                            .when(recording, |d| d.text_color(gpui_kit::white()))
                            .when(!enabled, |d| d.opacity(0.4))
                            .when(enabled, |d| {
                                d.cursor_pointer()
                                    .hover(|s| s.opacity(0.88))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.toggle_recording(&ToggleRecording, window, cx)
                                    }))
                            })
                            .role(Role::Button)
                            .aria_label(tooltip)
                            .child(Icon::new(icon).size_5()),
                    )
                    .child(self.render_wave(cx))
                    .child(
                        div()
                            .min_w(px(76.))
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(status),
                    )
                    .when(!self.is_busy(), |dock| {
                        dock.child(
                            Button::new("call")
                                .ghost()
                                .small()
                                .icon(gpui_kit::assets::IconName::Headset)
                                .when(self.current.is_none(), |b| b.label("Conversa online"))
                                .tooltip(
                                    "Gravar uma reunião ou chamada do Zoom, do Meet ou de qualquer programa: \
                                     o som do computador e o seu microfone (Ctrl+M)",
                                )
                                .disabled(!matches!(self.phase, Phase::Ready))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.record_call(&RecordCall, window, cx)
                                })),
                        )
                        .child(
                            Button::new("import")
                                .ghost()
                                .small()
                                .icon(gpui_kit::assets::IconName::Import)
                                .tooltip(if self.current.is_some() {
                                    "Importar áudios para este projeto (Ctrl+O)"
                                } else {
                                    "Importar áudios (Ctrl+O)"
                                })
                                .disabled(!self.can_import())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.choose_import(&Import, window, cx)
                                })),
                        )
                        .child(self.render_link(cx))
                    })
                    .when(self.current.is_some() && !self.is_busy(), |dock| {
                        dock.child(div().w(px(1.)).h_6().bg(theme.border))
                            .child(self.render_provider(cx))
                            .child(
                                Button::new("polish")
                                    .primary()
                                    .small()
                                    .label(if working { "Lapidando…" } else { "Lapidar" })
                                    .tooltip("Corrigir o texto com a LLM (Ctrl+L)")
                                    .loading(working)
                                    .disabled(!self.can_polish(cx))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.polish(&Polish, window, cx)
                                    })),
                            )
                    }),
            )
    }
}

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::toggle_recording))
            .on_action(cx.listener(Self::record_call))
            .on_action(cx.listener(Self::polish))
            .on_action(cx.listener(Self::reprocess))
            .on_action(cx.listener(Self::choose_import))
            .on_action(cx.listener(Self::toggle_playback))
            .on_action(cx.listener(Self::listen_again))
            .on_action(cx.listener(Self::cut_audio))
            .drag_over::<ExternalPaths>(|style, _, _, cx| style.bg(cx.theme().accent))
            .on_drop(cx.listener(|this, dropped: &ExternalPaths, window, cx| {
                let files = dropped.paths().iter().cloned().map(Source::File);
                this.import(files.collect(), window, cx)
            }))
            .on_action(cx.listener(Self::new_project))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| {
                this.sidebar_open = !this.sidebar_open;
                cx.notify();
            }))
            .size_full()
            .flex()
            .flex_col()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(self.render_title_bar(cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .when(self.sidebar_open, |d| d.child(self.render_sidebar(cx)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .flex_col()
                            .map(|d| match self.page {
                                Page::Projects => {
                                    d.child(self.render_page(cx)).child(self.render_dock(cx))
                                }
                                Page::Voices => d.child(self.render_voices(cx)),
                                Page::News => d.child(self.render_news(cx)),
                                Page::Diagrams => d.children(self.diagrams.clone()),
                                Page::Settings => d.child(self.render_settings(cx)),
                            }),
                    ),
            )
    }
}

/// Mexe na transcrição, ao contrário de lapidar.
fn is_speech(kind: Kind) -> bool {
    kind != Kind::Polishing
}

/// Trabalhos em andamento: o projeto e se é uma transcrição. Parar de gravar e revisar são o
/// mesmo trabalho.
fn jobs(clients: &[Client]) -> Vec<(String, bool)> {
    let live = clients.iter().filter_map(|client| client.live.as_ref());
    live.map(|live| (live.project.clone(), is_speech(live.kind)))
        .collect()
}

/// O que dizer depois de ligar o MCP.
fn mcp_notice(results: &[(Provider, anyhow::Result<bool>)]) -> String {
    let ready: Vec<_> = results
        .iter()
        .filter(|(_, result)| matches!(result, Ok(true)))
        .map(|(provider, _)| provider.label())
        .collect();
    let mut notice = if ready.is_empty() {
        "MCP ligado.".to_owned()
    } else {
        format!(
            "MCP ligado para {}. Se já estiver aberto, comece uma conversa nova nele.",
            ready.join(" e ")
        )
    };
    let errors: Vec<_> = results
        .iter()
        .filter_map(|(_, result)| result.as_ref().err())
        .collect();
    for error in &errors {
        notice += &format!(" Erro: {error:#}.");
    }
    if ready.is_empty() && errors.is_empty() {
        notice += " Não encontrei o Claude Code nem o Codex neste computador; instale um deles e \
                   ligue de novo.";
    }
    notice
}

#[cfg(test)]
mod tests {
    // Sem `*`: a GPUI tem o próprio `test`.
    use super::{Provider, mcp_notice};

    #[test]
    fn the_mcp_notice_says_what_was_connected() {
        let failed = || Err(anyhow::anyhow!("falhou"));
        let notice = |claude, chatgpt| {
            mcp_notice(&[(Provider::Claude, claude), (Provider::ChatGpt, chatgpt)])
        };
        assert!(notice(Ok(true), Ok(true)).contains("Claude e ChatGPT"));
        assert!(notice(Ok(false), Ok(false)).contains("Não encontrei"));
        let mixed = notice(Ok(true), failed());
        assert!(mixed.contains("para Claude.") && mixed.contains("falhou"));
        assert!(!notice(failed(), Ok(false)).contains("Não encontrei"));
    }
}
