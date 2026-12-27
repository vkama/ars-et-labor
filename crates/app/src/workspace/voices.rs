//! Aba de vozes: ouvir, dar nome, ver onde cada uma aparece e levar o nome para os textos.

use super::*;
use ars_core::{
    audio::{self, Playback},
    voices::{Appearance, Library, Voice},
};
use gpui_kit::component::input::{Input, InputState};
use std::time::SystemTime;

pub(super) struct Voices {
    library: Option<Library>,
    all: Vec<Voice>,
    stamp: Option<SystemTime>,
    selected: Option<u32>,
    name: Entity<InputState>,
    /// Aparição sem nome sobre a qual o projeto aberto pergunta, e a resposta sendo escrita.
    asking: Option<u32>,
    answer: Entity<InputState>,
    playing: Option<(u32, Playback)>,
    /// Quantos projetos já foram ouvidos, e o total.
    scanning: Option<(usize, usize)>,
}

const ROW: f32 = 46.;
const GRAPH_WIDTH: f32 = 520.;
const NODE: f32 = 150.;
/// Mais que isso não cabe de um jeito legível.
const MAX_NODES: usize = 8;

impl Voices {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Workspace>) -> Self {
        let answer = cx.new(|cx| InputState::new(window, cx).placeholder("Quem é?"));
        cx.subscribe_in(
            &answer,
            window,
            |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.answer_typed(window, cx);
                }
            },
        )
        .detach();
        Self {
            library: Library::open().ok(),
            all: Vec::new(),
            stamp: None,
            selected: None,
            name: cx.new(|cx| InputState::new(window, cx).placeholder("Nome desta pessoa")),
            asking: None,
            answer,
            playing: None,
            scanning: None,
        }
    }

    pub(super) fn stop(&mut self) {
        self.playing = None;
    }

    pub(super) fn is_scanning(&self) -> bool {
        self.scanning.is_some()
    }

    fn selected(&self) -> Option<&Voice> {
        self.all.iter().find(|v| Some(v.id) == self.selected)
    }

    fn find(&self, appearance: u32) -> Option<(&Voice, &Appearance)> {
        self.all.iter().find_map(|voice| {
            let found = voice.appearances.iter().find(|a| a.id == appearance)?;
            Some((voice, found))
        })
    }
}

impl Workspace {
    /// Lê as vozes de novo se elas mudaram, aqui ou pelo servidor MCP.
    pub(super) fn reload_voices(&mut self, cx: &mut Context<Self>) {
        let Some(library) = self.voices.library.clone() else {
            return;
        };
        let stamp = library.stamp();
        if stamp == self.voices.stamp {
            return;
        }
        let voices = library.voices();
        if let Some(voices) = self.report(voices, cx) {
            self.voices.all = voices;
        }
        self.voices.stamp = stamp;
        cx.notify();
    }

    pub(super) fn open_voices(
        &mut self,
        voice: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.page = Page::Voices;
        self.notice = None;
        self.reload_voices(cx);
        let all = &self.voices.all;
        let first = all.iter().find(|v| v.is_recurring()).or(all.first());
        let voice = voice
            .or(self.voices.selected().map(|v| v.id))
            .or(first.map(|v| v.id));
        if let Some(voice) = voice {
            self.select_voice(voice, window, cx);
        }
        cx.notify();
    }

    fn select_voice(&mut self, id: u32, window: &mut Window, cx: &mut Context<Self>) {
        self.voices.selected = Some(id);
        self.voices.playing = None;
        let name = self.voices.selected().and_then(|voice| {
            let suggested = || voice.suggested_name().map(str::to_owned);
            voice.name.clone().or_else(suggested)
        });
        self.voices.name.update(cx, |input, cx| {
            input.set_value(name.unwrap_or_default(), window, cx)
        });
        cx.notify();
    }

    fn change_voices<T>(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&Library) -> anyhow::Result<T>,
    ) -> Option<T> {
        let library = self.voices.library.clone()?;
        let done = self.report(change(&library), cx);
        self.reload_voices(cx);
        done
    }

    fn name_voice(&mut self, voice: u32, window: &mut Window, cx: &mut Context<Self>) {
        self.notice = None;
        let name = self.voices.name.read(cx).value().to_string();
        if let Some(kept) = self.change_voices(cx, |library| library.name(voice, &name)) {
            self.select_voice(kept, window, cx);
        }
    }

    /// Vozes sem nome do projeto, de quem mais falou para quem menos falou.
    fn unknown(&self, project: &str) -> Vec<(&Voice, &Appearance)> {
        let all = self.voices.all.iter();
        let all = all.flat_map(|voice| voice.appearances.iter().map(move |a| (voice, a)));
        let mut unknown: Vec<_> = all
            .filter(|(voice, a)| a.project == project && a.is_unknown(voice))
            .collect();
        unknown.sort_by(|a, b| b.1.seconds.total_cmp(&a.1.seconds));
        unknown
    }

    /// Passa para a próxima voz sem nome do projeto aberto, já com o nome que a conversa revelou.
    pub(super) fn ask_about_voices(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let project = self.current.as_ref().map(Project::id);
        let next = project.and_then(|project| {
            let (voice, appearance) = self.unknown(&project).into_iter().next()?;
            Some((
                appearance.id,
                voice.suggested_name().unwrap_or_default().to_owned(),
            ))
        });
        let id = next.as_ref().map(|(id, _)| *id);
        if id == self.voices.asking {
            return; // não apaga o que está sendo escrito
        }
        self.voices.asking = id;
        let name = next.map(|(_, name)| name).unwrap_or_default();
        self.voices
            .answer
            .update(cx, |input, cx| input.set_value(name, window, cx));
        cx.notify();
    }

    fn answer_typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.voices.answer.read(cx).value().to_string();
        self.answer(&name, window, cx);
    }

    /// Diz de quem é a voz em questão: guarda o nome, ou a junta à voz que já o tem, e troca a
    /// marcação neste projeto.
    fn answer(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let asked = self.voices.asking.and_then(|id| self.voices.find(id));
        let Some((voice, id)) = asked.map(|(voice, a)| (voice.id, a.id)) else {
            return;
        };
        self.notice = None;
        self.voices.playing = None;
        if self
            .change_voices(cx, |library| library.name(voice, name))
            .is_none()
        {
            return;
        }
        let outdated = |(voice, _): (&Voice, &Appearance)| voice.outdated().any(|a| a.id == id);
        if self.voices.find(id).is_some_and(outdated) {
            self.update_texts(&[id], window, cx);
        }
        self.ask_about_voices(window, cx);
    }

    fn title_of(&self, project: &str) -> String {
        let found = self.projects.iter().find(|p| p.id() == project);
        found.map_or("Projeto de outra pasta ou apagado".into(), |p| {
            p.title().to_owned()
        })
    }

    /// Troca a marcação da voz pelo nome dela, nos textos em que ela aparece.
    fn update_texts(&mut self, appearances: &[u32], window: &mut Window, cx: &mut Context<Self>) {
        self.notice = None;
        self.flush(cx);
        let mut changed = 0;
        for &id in appearances {
            let Some((voice, appearance)) = self.voices.find(id) else {
                continue;
            };
            let (Some(name), Some(label)) = (voice.name.clone(), appearance.label.clone()) else {
                continue;
            };
            let project = self.projects.iter().find(|p| p.id() == appearance.project);
            let Some(project) = project.cloned() else {
                continue; // apagado, ou em outra pasta de projetos
            };
            if self.is_working_on(&project) {
                self.notice = Some(format!(
                    "\"{}\" está em uso agora; troque o nome quando terminar.",
                    project.title()
                ));
                continue;
            }
            if let Some(count) = self.report(project.rename_speaker(&label, &name), cx) {
                changed += count;
                self.change_voices(cx, |library| match count {
                    // A marcação foi editada à mão: não há o que trocar.
                    0 => library.settle(id),
                    _ => library.relabel(id, &name),
                });
            }
        }
        if !self.is_live() {
            let current = self.current.clone();
            self.show(current, self.stage, window, cx);
        }
        self.notice.get_or_insert(match changed {
            0 => "Não encontrei essa marcação nos textos.".into(),
            1 => "Uma fala atualizada. A versão anterior está na pasta do projeto.".into(),
            n => format!("{n} falas atualizadas. As versões anteriores estão na pasta do projeto."),
        });
        cx.notify();
    }

    fn is_working_on(&self, project: &Project) -> bool {
        let is_open = self
            .current
            .as_ref()
            .is_some_and(|p| p.dir() == project.dir());
        (self.is_live() && is_open)
            || self.polishing.as_deref() == Some(project.dir())
            || self.remote(&project.id()).is_some()
    }

    fn play(&mut self, appearance: u32, cx: &mut Context<Self>) {
        let was = self.voices.playing.take();
        cx.notify();
        if was.is_some_and(|(id, playback)| id == appearance && playback.is_playing()) {
            return;
        }
        let Some(library) = &self.voices.library else {
            return;
        };
        self.listening.pause();
        let started = Playback::start(&library.sample(appearance));
        let Some(playback) = self.report(started, cx) else {
            return;
        };
        self.voices.playing = Some((appearance, playback));
        cx.spawn(async move |this, cx| {
            loop {
                let pause = Duration::from_millis(200);
                cx.background_executor().timer(pause).await;
                let playing = this.update(cx, |this, cx| {
                    let current = this.voices.playing.as_ref();
                    let playing = current.is_some_and(|(_, p)| p.is_playing());
                    if !playing {
                        this.voices.playing = None;
                        cx.notify();
                    }
                    playing
                });
                if !playing.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
    }

    /// Guarda quem falou na gravação que acabou.
    pub(super) fn remember_voices(
        &mut self,
        project: &Project,
        replace: bool,
        cx: &mut Context<Self>,
    ) {
        let heard = std::mem::take(&mut self.heard);
        if heard.is_empty() {
            return;
        }
        let saved = ars_core::voices::remember(&project.id(), heard, &self.live, replace);
        self.report(saved.context("não foi possível guardar as vozes"), cx);
        self.reload_voices(cx);
    }

    fn unheard(&self) -> Vec<Project> {
        let known = |p: &Project| {
            let mut all = self.voices.all.iter().flat_map(|v| &v.appearances);
            all.any(|a| a.project == p.id())
        };
        let projects = self.projects.iter();
        projects
            .filter(|p| !p.audios().is_empty() && !known(p))
            .cloned()
            .collect()
    }

    /// Procura vozes em gravações de antes de o app se lembrar delas.
    fn scan(&mut self, cx: &mut Context<Self>) {
        let (Some(engine), Some(library)) = (self.engine.clone(), self.voices.library.clone())
        else {
            return;
        };
        let projects = self.unheard();
        if projects.is_empty() || self.voices.scanning.is_some() {
            return;
        }
        self.notice = None;
        let total = projects.len();
        let how = self.settings.recognition;
        let before = self
            .voices
            .all
            .iter()
            .map(|v| v.appearances.len())
            .sum::<usize>();
        self.voices.scanning = Some((0, total));
        cx.spawn(async move |this, cx| {
            let mut failed = None;
            for (done, project) in projects.into_iter().enumerate() {
                let (engine, library) = (engine.clone(), library.clone());
                let heard = cx
                    .background_spawn(async move {
                        let heard = audio::listen_for_voices(&project.audios(), &engine)?;
                        library.record(&project.id(), &heard, false, how)
                    })
                    .await;
                failed = failed.or(heard.err());
                let updated = this.update(cx, |this, cx| {
                    this.voices.scanning = Some((done + 1, total));
                    this.reload_voices(cx);
                    cx.notify();
                });
                if updated.is_err() {
                    return;
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.voices.scanning = None;
                let after = this
                    .voices
                    .all
                    .iter()
                    .map(|v| v.appearances.len())
                    .sum::<usize>();
                this.notice = Some(match (failed, after.saturating_sub(before)) {
                    (Some(error), _) => format!("Uma gravação não pôde ser ouvida: {error:#}"),
                    (None, 0) => "Nenhuma voz falou o bastante para ser reconhecida: são precisos \
                                  3 segundos."
                        .into(),
                    (None, 1) => "Pronto: encontrei uma voz.".into(),
                    (None, n) => format!("Pronto: encontrei {n} vozes nessas gravações."),
                });
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    // --- Desenho ----------------------------------------------------------------------------

    fn render_play(&self, appearance: u32, cx: &mut Context<Self>) -> Button {
        let current = self.voices.playing.as_ref();
        let playing = current.is_some_and(|(playing, _)| *playing == appearance);
        Button::new(("play", appearance))
            .ghost()
            .small()
            .icon(if playing {
                gpui_kit::assets::IconName::Square
            } else {
                gpui_kit::assets::IconName::Play
            })
            .tooltip(if playing { "Parar" } else { "Ouvir esta voz" })
            .on_click(cx.listener(move |this, _, _, cx| this.play(appearance, cx)))
    }

    /// Pergunta de quem é uma voz sem nome, uma por vez, e resolve ali mesmo.
    fn render_question(
        &self,
        project: &str,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let theme = cx.theme().clone();
        let unknown = self.unknown(project);
        let (voice, appearance) = *unknown
            .iter()
            .find(|(_, a)| Some(a.id) == self.voices.asking)?;
        let (voice_id, id) = (voice.id, appearance.id);
        let who = match &appearance.label {
            Some(label) => format!("{label} · {:.0} s de fala", appearance.seconds),
            None => "Quem fala aqui".into(),
        };
        let about = match voice.projects().len() {
            1 => "Voz nova".to_owned(),
            n => format!("Voz sem nome, em {n} projetos"),
        };
        let more = match unknown.len() - 1 {
            0 => None,
            1 => Some("Depois desta, falta mais uma voz.".to_owned()),
            n => Some(format!("Depois desta, faltam mais {n} vozes.")),
        };
        // As mais parecidas primeiro.
        let mut known: Vec<_> = self
            .voices
            .all
            .iter()
            .filter_map(|v| Some((v.resembles(appearance), v.name.clone()?)))
            .collect();
        known.sort_by(|a, b| b.0.total_cmp(&a.0));
        let known: Vec<String> = known.into_iter().map(|(_, name)| name).collect();
        let workspace = cx.entity().downgrade();
        Some(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .px_3()
                .py_2()
                .rounded(theme.radius)
                .bg(theme.muted)
                .text_sm()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(self.render_play(id, cx))
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(about))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_color(theme.muted_foreground)
                                .child(who),
                        )
                        .child(div().flex_1())
                        .child(
                            Button::new("open-voice")
                                .ghost()
                                .xsmall()
                                .label("Abrir em Vozes")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_voices(Some(voice_id), window, cx)
                                })),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(div().w(px(200.)).child(Input::new(&self.voices.answer)))
                        .child(
                            Button::new("answer")
                                .primary()
                                .small()
                                .label("Dar este nome")
                                .tooltip("Guarda a voz e troca a marcação no texto (Enter)")
                                .on_click(
                                    cx.listener(|this, _, window, cx| {
                                        this.answer_typed(window, cx)
                                    }),
                                ),
                        )
                        .when(!known.is_empty(), |d| {
                            d.child(
                                Button::new("known")
                                    .ghost()
                                    .small()
                                    .label("É alguém conhecido")
                                    .dropdown_caret(true)
                                    .dropdown_menu_with_anchor(
                                        Anchor::BottomLeft,
                                        move |menu, _, _| {
                                            known.iter().cloned().fold(menu, |menu, name| {
                                                let workspace = workspace.clone();
                                                menu.item(
                                                    PopupMenuItem::new(name.clone()).on_click(
                                                        move |_, window, cx| {
                                                            let _ =
                                                                workspace.update(cx, |this, cx| {
                                                                    this.answer(&name, window, cx)
                                                                });
                                                        },
                                                    ),
                                                )
                                            })
                                        },
                                    ),
                            )
                        })
                        .child(
                            Button::new("skip")
                                .ghost()
                                .small()
                                .label("Pular")
                                .tooltip("Deixa sem nome e não pergunta de novo neste projeto")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.voices.playing = None;
                                    this.change_voices(cx, |l| l.settle(id));
                                    this.ask_about_voices(window, cx);
                                })),
                        ),
                )
                .children(more.map(|more| {
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(more)
                })),
        )
    }

    /// Quem o app reconheceu no projeto aberto, com o que dá para fazer a respeito.
    pub(super) fn render_recognized(
        &self,
        project: &Project,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let id = project.id();
        let row = || {
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .px_3()
                .py_2()
                .rounded(theme.radius)
                .bg(theme.muted)
                .text_sm()
        };
        let mut rows = Vec::new();
        let mut names = Vec::new();
        for voice in &self.voices.all {
            for appearance in voice.appearances.iter().filter(|a| a.project == id) {
                let appearance_id = appearance.id;
                if voice.outdated().any(|a| a.id == appearance_id) {
                    let label = appearance.label.clone().unwrap_or_default();
                    rows.push(
                        row()
                            .child(self.render_play(appearance_id, cx))
                            .child(format!("{label} parece ser {}.", voice.title()))
                            .child(
                                Button::new(("rename", appearance_id))
                                    .primary()
                                    .xsmall()
                                    .label("Trocar no texto")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.update_texts(&[appearance_id], window, cx)
                                    })),
                            )
                            .child(
                                Button::new(("keep", appearance_id))
                                    .ghost()
                                    .xsmall()
                                    .label("Manter")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.change_voices(cx, |l| l.settle(appearance_id));
                                    })),
                            )
                            .child(
                                Button::new(("wrong", appearance_id))
                                    .ghost()
                                    .xsmall()
                                    .label("Não é esta pessoa")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.change_voices(cx, |l| l.separate(appearance_id));
                                        this.ask_about_voices(window, cx);
                                    })),
                            ),
                    );
                } else if let Some(name) = &voice.name {
                    names.push(name.clone());
                }
            }
        }
        let question = self.render_question(&id, cx);
        names.dedup();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .when(!names.is_empty(), |d| {
                d.child(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(format!("Vozes reconhecidas: {}", names.join(", "))),
                )
            })
            .children(rows)
            .children(question)
    }

    pub(super) fn render_voices(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let unheard = self.unheard().len();
        let can_scan = self.engine.is_some() && self.settings.remember_voices;
        let scan = match self.voices.scanning {
            Some((done, total)) => Some(format!("Ouvindo {} de {total}…", done + 1)),
            None if unheard == 1 => Some("Procurar em 1 gravação antiga".into()),
            None if unheard > 1 => Some(format!("Procurar em {unheard} gravações antigas")),
            None => None,
        };
        let list = self.voices.all.iter().map(|voice| {
            let id = voice.id;
            let selected = self.voices.selected == Some(id);
            let count = voice.projects().len();
            let about = match (count, voice.is_recurring()) {
                (1, _) => "1 projeto".to_owned(),
                (n, true) => format!("{n} projetos · quem é?"),
                (n, false) => format!("{n} projetos"),
            };
            div()
                .id(("voice", id))
                .flex_none()
                .px_3()
                .py_2()
                .rounded(theme.radius)
                .cursor_pointer()
                .hover(|s| s.bg(theme.accent))
                .when(selected, |d| d.bg(theme.accent))
                .child(div().text_sm().truncate().child(voice.title()))
                .child(
                    div()
                        .text_xs()
                        .text_color(if voice.is_recurring() {
                            theme.primary
                        } else {
                            theme.muted_foreground
                        })
                        .child(about),
                )
                .on_click(cx.listener(move |this, _, window, cx| this.select_voice(id, window, cx)))
        });
        let list: Vec<_> = list.collect();
        let empty = list.is_empty();
        div()
            .flex_1()
            .min_h_0()
            .p_6()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .text_2xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Vozes"),
                    )
                    .child(div().flex_1())
                    .when(scan.is_none() && !self.projects.is_empty(), |d| {
                        d.child(
                            div()
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child("Todas as gravações já foram ouvidas"),
                        )
                    })
                    .children(scan.map(|label| {
                        Button::new("scan")
                            .ghost()
                            .small()
                            .label(label)
                            .tooltip(if !self.settings.remember_voices {
                                "A memória de vozes está desligada em Configurações"
                            } else if self.engine.is_none() {
                                "O modelo de fala ainda está carregando"
                            } else {
                                "Reconhece quem fala, sem mudar os textos"
                            })
                            .loading(self.voices.scanning.is_some())
                            .disabled(!can_scan)
                            .on_click(cx.listener(|this, _, _, cx| this.scan(cx)))
                    })),
            )
            .children(self.render_notice(cx))
            .child(if empty {
                div()
                    .text_color(theme.muted_foreground)
                    .child(if self.settings.remember_voices {
                        "As vozes aparecem aqui depois de uma gravação ou importação."
                    } else {
                        "A memória de vozes está desligada em Configurações."
                    })
                    .into_any_element()
            } else {
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .gap_6()
                    .child(
                        div()
                            .id("voices")
                            .w(px(180.))
                            .flex_none()
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .children(list),
                    )
                    .children(self.voices.selected().map(|v| self.render_voice(v, cx)))
                    .into_any_element()
            })
            .into_any_element()
    }

    fn render_voice(&self, voice: &Voice, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let id = voice.id;
        let outdated: Vec<u32> = voice
            .outdated()
            .filter(|a| self.projects.iter().any(|p| p.id() == a.project))
            .map(|a| a.id)
            .collect();
        let typed = self.voices.name.read(cx).value().trim().to_lowercase();
        let taken = self.voices.all.iter().any(|other| {
            let name = other.name.as_ref().map(|n| n.to_lowercase());
            other.id != id && name.is_some_and(|n| n == typed)
        });
        let several = voice.appearances.len() > 1;
        let appearances = voice.appearances.iter().map(|appearance| {
            let appearance_id = appearance.id;
            let label = match &appearance.label {
                Some(label) => format!("como \"{label}\" · {:.0} s", appearance.seconds),
                None => format!("{:.0} s", appearance.seconds),
            };
            div()
                .flex()
                .items_center()
                .gap_2()
                .text_sm()
                .child(self.render_play(appearance_id, cx))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .child(self.title_of(&appearance.project)),
                )
                .child(
                    div()
                        .flex_none()
                        .text_color(theme.muted_foreground)
                        .child(label),
                )
                .child(div().flex_1())
                .when(several, |d| {
                    d.child(
                        Button::new(("separate", appearance_id))
                            .ghost()
                            .xsmall()
                            .label("Não é esta voz")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.change_voices(cx, |l| l.separate(appearance_id));
                            })),
                    )
                })
        });
        let appearances: Vec<_> = appearances.collect();
        div()
            .id("voice")
            .flex_1()
            .min_w_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().w(px(260.)).child(Input::new(&self.voices.name)))
                    .child(
                        Button::new("name")
                            .primary()
                            .small()
                            .label(match (taken, &voice.name) {
                                (true, _) => "Juntar as duas vozes",
                                (_, Some(_)) => "Renomear",
                                (_, None) => "Dar este nome",
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.name_voice(id, window, cx)
                            })),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("forget")
                            .ghost()
                            .small()
                            .label("Esquecer")
                            .tooltip("Apaga a impressão vocal e os trechos; os textos ficam")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.voices.playing = None;
                                this.change_voices(cx, |library| library.forget(id));
                            })),
                    ),
            )
            .when(!outdated.is_empty(), |d| {
                let count = outdated.len();
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .py_2()
                        .rounded(theme.radius)
                        .bg(theme.muted)
                        .text_sm()
                        .child(match count {
                            1 => format!(
                                "Usar \"{}\" no texto em que esta voz aparece?",
                                voice.title()
                            ),
                            n => format!(
                                "Usar \"{}\" nos {n} textos em que esta voz aparece?",
                                voice.title()
                            ),
                        })
                        .child(
                            Button::new("update")
                                .primary()
                                .xsmall()
                                .label("Atualizar")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.update_texts(&outdated, window, cx)
                                })),
                        ),
                )
            })
            .child(self.render_graph(voice, cx))
            .children(appearances)
    }

    /// A voz, os projetos em que ela aparece e quem mais fala neles.
    fn render_graph(&self, voice: &Voice, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let projects: Vec<&str> = voice.projects().into_iter().rev().take(MAX_NODES).collect();
        let others: Vec<&Voice> = self
            .voices
            .all
            .iter()
            .filter(|v| v.id != voice.id && projects.iter().any(|p| v.projects().contains(p)))
            .take(MAX_NODES)
            .collect();
        let rows = projects.len().max(others.len()).max(1);
        let height = rows as f32 * ROW;
        // Centro vertical do nó `i` de uma coluna com `count`.
        let middle = move |i: usize, count: usize| height * (i as f32 + 0.5) / count.max(1) as f32;
        let column = |n: usize| n as f32 * (GRAPH_WIDTH - NODE) / 2.;

        let mut edges: Vec<(f32, f32, f32)> = Vec::new(); // x inicial, y inicial, y final
        for (i, project) in projects.iter().enumerate() {
            let y = middle(i, projects.len());
            edges.push((column(0) + NODE, height / 2., y));
            for (j, other) in others.iter().enumerate() {
                if other.projects().contains(project) {
                    edges.push((column(1) + NODE, y, middle(j, others.len())));
                }
            }
        }
        let gap = column(1) - NODE;
        let line = theme.muted_foreground.opacity(0.5);
        let drawing = canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                for &(x, from, to) in &edges {
                    let at = |x: f32, y: f32| bounds.origin + point(px(x), px(y));
                    let mut path = PathBuilder::stroke(px(1.5));
                    path.move_to(at(x, from));
                    path.cubic_bezier_to(
                        at(x + gap, to),
                        at(x + gap / 2., from),
                        at(x + gap / 2., to),
                    );
                    if let Ok(path) = path.build() {
                        window.paint_path(path, line);
                    }
                }
            },
        )
        .absolute()
        .size_full();

        let node = |x: f32, y: f32, text: String| {
            div()
                .absolute()
                .left(px(x))
                .top(px(y - 15.))
                .w(px(NODE))
                .h(px(30.))
                .px_3()
                .flex()
                .items_center()
                .rounded_full()
                .border_1()
                .border_color(theme.border)
                .bg(theme.popover)
                .text_xs()
                .child(div().min_w_0().truncate().child(text))
        };
        let project_nodes = projects.iter().enumerate().map(|(i, &project)| {
            let target = self.projects.iter().find(|p| p.id() == project).cloned();
            node(column(1), middle(i, projects.len()), self.title_of(project))
                .id(("graph-project", i))
                .rounded(theme.radius)
                .cursor_pointer()
                .hover(|s| s.bg(theme.accent))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(project) = target.clone() {
                        this.open(project, window, cx)
                    }
                }))
        });
        let project_nodes: Vec<_> = project_nodes.collect();
        let other_nodes = others.iter().enumerate().map(|(j, other)| {
            let id = other.id;
            node(column(2), middle(j, others.len()), other.title())
                .id(("graph-voice", id))
                .cursor_pointer()
                .hover(|s| s.bg(theme.accent))
                .on_click(cx.listener(move |this, _, window, cx| this.select_voice(id, window, cx)))
        });
        let other_nodes: Vec<_> = other_nodes.collect();
        div()
            .relative()
            .flex_none()
            .w(px(GRAPH_WIDTH))
            .h(px(height))
            .child(drawing)
            .child(
                node(column(0), height / 2., voice.title())
                    .bg(theme.primary)
                    .text_color(theme.primary_foreground),
            )
            .children(project_nodes)
            .children(other_nodes)
    }
}
