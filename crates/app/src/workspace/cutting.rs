//! Cortar um trecho do áudio pelo texto: selecionar, ouvir o corte e salvar.
//!
//! Tudo acontece ao lado da seleção, e o que toca é o próprio áudio que será salvo.

use super::*;
use ars_core::{
    cut::{self, Clip},
    player::Player,
    timing,
};
use gpui_kit::{
    base::input::{Copy, Cut, Paste, SelectAll},
    component::{
        native_menu::NativeMenu,
        slider::{Slider, SliderEvent, SliderState},
        spinner::Spinner,
    },
};
use std::{
    ops::Range,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

/// Espaço que a ação ocupa acima ou abaixo da seleção.
const ROOM: Pixels = px(52.);
const GAP: Pixels = px(6.);

pub(super) struct Cutting {
    /// Só existe depois que a pessoa pede um corte.
    open: Option<Open>,
    slider: Entity<SliderState>,
    /// A seleção ainda está sendo feita com o mouse.
    selecting: bool,
}

struct Open {
    selection: Range<usize>,
    state: State,
    /// Interrompe o preparo.
    cancel: Arc<AtomicBool>,
}

enum State {
    /// Com a fração já ouvida, se a gravação ainda não tinha sido ouvida.
    Preparing(Option<f32>),
    Ready {
        clip: Arc<Clip>,
        player: Player,
        /// As pontas do texto são iguais ao que foi dito.
        sure: bool,
        saving: bool,
    },
}

impl Drop for Open {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl Cutting {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Workspace>) -> Self {
        let slider = cx.new(|_| SliderState::new().min(0.).max(1.).step(0.01));
        cx.subscribe_in(&slider, window, |this, _, event: &SliderEvent, _, cx| {
            if let (SliderEvent::Change(value), Some(player)) = (event, this.cutting.player()) {
                player.seek(f64::from(value.end()));
                cx.notify();
            }
        })
        .detach();
        Self {
            open: None,
            slider,
            selecting: false,
        }
    }

    fn player(&self) -> Option<&Player> {
        match &self.open.as_ref()?.state {
            State::Ready { player, .. } => Some(player),
            State::Preparing(_) => None,
        }
    }

    pub(super) fn is_playing(&self) -> bool {
        self.player().is_some_and(Player::is_playing)
    }

    pub(super) fn pause(&self) {
        if let Some(player) = self.player() {
            player.pause();
        }
    }

    pub(super) fn close(&mut self) {
        self.open = None;
    }

    pub(super) fn take_error(&self) -> Option<String> {
        self.player().and_then(Player::take_error)
    }
}

/// Onde a ação aparece, em coordenadas da janela.
#[derive(Clone, Copy, PartialEq)]
struct Spot {
    at: Point<Pixels>,
    anchor: Anchor,
}

/// Acima do começo da seleção, ou abaixo do fim. Se nenhum dos dois couber na tela, embaixo do
/// texto.
fn spot(editor: &TextareaState, selection: &Range<usize>) -> Spot {
    let view = editor.input_bounds();
    let caret = |at: usize| editor.range_to_bounds(&(at..at));
    if let Some(start) = caret(selection.start)
        && start.top() - ROOM >= view.top()
        && start.bottom() <= view.bottom()
    {
        return Spot {
            at: point(start.left(), start.top() - GAP),
            anchor: Anchor::BottomLeft,
        };
    }
    if let Some(end) = caret(selection.end)
        && end.top() >= view.top()
        && end.bottom() + ROOM <= view.bottom()
    {
        return Spot {
            at: point(end.left(), end.bottom() + GAP),
            anchor: Anchor::TopLeft,
        };
    }
    Spot {
        at: point(view.center().x, view.bottom() - GAP),
        anchor: Anchor::BottomCenter,
    }
}

impl Workspace {
    /// Outra seleção é outro corte.
    pub(super) fn selection_changed(&mut self, cx: &mut Context<Self>) {
        let selection = self.editor.read(cx).selected_range();
        let open = self.cutting.open.as_ref();
        if open.is_some_and(|open| open.selection != selection) {
            self.cutting.close();
            cx.notify();
        }
    }

    pub(super) fn selecting(&mut self, selecting: bool, cx: &mut Context<Self>) {
        if self.cutting.selecting != selecting {
            self.cutting.selecting = selecting;
            cx.notify();
        }
    }

    /// Prepara o corte do trecho selecionado e o toca. Se já estiver pronto, toca ou pausa.
    pub(super) fn cut_audio(&mut self, _: &CutAudio, window: &mut Window, cx: &mut Context<Self>) {
        if self.page != Page::Projects || self.is_busy() {
            return;
        }
        if self.cutting.open.is_some() {
            self.toggle_cut(window, cx);
            return;
        }
        let Some(project) = &self.current else {
            return;
        };
        let audios = project.audios();
        let editor = self.editor.read(cx);
        let selection = editor.selected_range();
        let text = editor.value().to_string();
        let blank = text
            .get(selection.clone())
            .is_none_or(|t| t.trim().is_empty());
        let engine = self.engine.clone();
        let problem = match &engine {
            _ if audios.is_empty() => "Este projeto não tem áudio.",
            _ if blank => "Selecione no texto o trecho que você quer cortar do áudio.",
            None => "O modelo de fala ainda não carregou. Tente de novo em instantes.",
            Some(_) => "",
        };
        let Some(engine) = engine.filter(|_| problem.is_empty()) else {
            self.notice = Some(problem.into());
            cx.notify();
            return;
        };
        self.notice = None;
        self.listening.pause();
        let cancel = Arc::<AtomicBool>::default();
        self.cutting.open = Some(Open {
            selection: selection.clone(),
            state: State::Preparing(None),
            cancel: cancel.clone(),
        });

        let (tx, rx) = async_channel::unbounded();
        let cancelled = cancel.clone();
        let work = cx.background_spawn(async move {
            let mut heard = Vec::new();
            for (i, audio) in audios.iter().enumerate() {
                let words = timing::listen(audio, Some(&engine), |_, done| {
                    let _ = tx.try_send((i as f32 + done) / audios.len() as f32);
                    !cancel.load(Ordering::Relaxed)
                })?;
                if cancel.load(Ordering::Relaxed) {
                    return Ok(None);
                }
                heard.push(words.unwrap_or_default());
            }
            let chosen = timing::chosen(&text, &heard.concat(), selection).context(
                "Não achei este trecho no áudio. O texto dele difere demais do que foi dito.",
            )?;
            let cut = cut::find(&engine, &audios, &heard, chosen.words)?;
            let clip = cut::extract(&audios, &cut)?;
            let player = Player::open(&[clip.path().to_owned()])?;
            anyhow::Ok(Some((clip, player, chosen.sure)))
        });
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(done) = rx.recv().await {
                let _ = this.update(cx, |this, cx| {
                    if !cancelled.load(Ordering::Relaxed)
                        && let Some(open) = &mut this.cutting.open
                    {
                        open.state = State::Preparing(Some(done));
                        cx.notify();
                    }
                });
            }
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                // Fechado, ou trocado por outro, enquanto preparava.
                if cancelled.load(Ordering::Relaxed) {
                    return;
                }
                let Some(Some((clip, player, sure))) = this.report(result, cx) else {
                    this.cutting.close();
                    cx.notify();
                    return;
                };
                let seconds = clip.seconds() as f32;
                this.cutting.slider.update(cx, |slider, cx| {
                    slider.set_max(seconds.max(0.01), window, cx);
                    slider.set_value(0., window, cx);
                });
                if let Some(open) = &mut this.cutting.open {
                    open.state = State::Ready {
                        clip: Arc::new(clip),
                        player,
                        sure,
                        saving: false,
                    };
                }
                this.toggle_cut(window, cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn toggle_cut(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(player) = self.cutting.player() else {
            return;
        };
        if player.is_playing() {
            player.pause();
        } else if !self.microphone_open() {
            self.listening.pause();
            self.voices.stop();
            player.play();
            self.tick(window, cx);
        }
        cx.notify();
    }

    pub(super) fn show_cut_position(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(player) = self.cutting.player() {
            let position = player.position() as f32;
            self.cutting.slider.update(cx, |slider, cx| {
                slider.set_value(position, window, cx);
            });
        }
    }

    fn save_cut(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = &self.current else {
            return;
        };
        let Some(open) = &mut self.cutting.open else {
            return;
        };
        let State::Ready {
            clip,
            player,
            saving,
            ..
        } = &mut open.state
        else {
            return;
        };
        if std::mem::replace(saving, true) {
            return;
        }
        player.pause();
        let clip = clip.clone();
        let cancelled = open.cancel.clone();
        let name = file_name(&self.editor.read(cx).value(), open.selection.clone());
        let target = cx.prompt_for_new_path(project.dir(), Some(&name));
        cx.spawn_in(window, async move |this, cx| {
            let result = async {
                let Some(path) = target.await?? else {
                    return Ok(None);
                };
                let path = with_extension(path)?;
                let saved = cx.background_spawn(async move {
                    clip.save(&path)?;
                    anyhow::Ok((path, clip.seconds()))
                });
                saved.await.map(Some)
            }
            .await;
            let _ = this.update(cx, |this, cx| {
                let result = this.report(result, cx);
                let same = !cancelled.load(Ordering::Relaxed);
                if let Some(Some((path, seconds))) = result {
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    this.notice = Some(format!("Corte salvo: {name} ({} s).", decimal(seconds)));
                    if same {
                        this.cutting.close();
                    }
                } else if same
                    && let Some(open) = &mut this.cutting.open
                    && let State::Ready { saving, .. } = &mut open.state
                {
                    *saving = false;
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    // --- Desenho ----------------------------------------------------------------------------

    /// O menu do botão direito no texto.
    pub(super) fn text_menu(
        &self,
    ) -> impl Fn(NativeMenu, &mut Window, &mut App) -> NativeMenu + use<> {
        let editor = self.editor.downgrade();
        let has_audio = self
            .current
            .as_ref()
            .is_some_and(|p| !p.audios().is_empty());
        move |menu, _, cx| {
            let selected = editor
                .upgrade()
                .is_some_and(|editor| !editor.read(cx).selected_range().is_empty());
            let menu = if has_audio {
                menu.menu_with_disabled("Cortar áudio do trecho", !selected, Box::new(CutAudio))
                    .separator()
            } else {
                menu
            };
            menu.menu_with_disabled("Recortar", !selected, Box::new(Cut))
                .menu_with_disabled("Copiar", !selected, Box::new(Copy))
                .menu("Colar", Box::new(Paste))
                .separator()
                .menu("Selecionar tudo", Box::new(SelectAll))
        }
    }

    /// A ação sobre o texto selecionado, que vira a prévia do corte.
    pub(super) fn render_cut(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let project = self.current.as_ref()?;
        let editor = self.editor.read(cx);
        let selection = editor.selected_range();
        let value = editor.value();
        let blank = value
            .get(selection.clone())
            .is_none_or(|t| t.trim().is_empty());
        if self.cutting.selecting || blank || project.audios().is_empty() {
            return None;
        }
        let place = spot(editor, &selection);
        let theme = cx.theme().clone();
        let content = match self.cutting.open.as_ref().map(|open| &open.state) {
            None => Button::new("cut-audio")
                .ghost()
                .small()
                .icon(gpui_kit::assets::IconName::Scissors)
                .label("Cortar áudio")
                .tooltip("Ouvir e salvar só este trecho (Ctrl+Shift+E)")
                .on_click(cx.listener(|this, _, window, cx| this.cut_audio(&CutAudio, window, cx)))
                .into_any_element(),
            Some(State::Preparing(done)) => {
                let label = match done {
                    Some(done) => format!("Ouvindo a gravação… {:.0}%", done * 100.),
                    None => "Preparando o corte…".into(),
                };
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .pl_2()
                    .child(Spinner::new().small())
                    .child(div().text_sm().child(label))
                    .child(self.render_close(cx))
                    .into_any_element()
            }
            Some(State::Ready {
                clip,
                player,
                sure,
                saving,
            }) => self
                .render_preview(clip, player, *sure, *saving, cx)
                .into_any_element(),
        };
        let editor = self.editor.clone();
        // A posição vem do último desenho do texto; se ele mudou neste, desenha de novo.
        let follow = canvas(
            |_, _, _| (),
            move |_, _, window, cx| {
                if spot(editor.read(cx), &selection) != place {
                    window.request_animation_frame();
                }
            },
        )
        .absolute()
        .size_0();
        let action = div()
            .occlude()
            .cursor_default()
            .p_1()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .shadow_lg()
            .child(content);
        Some(
            div().absolute().child(follow).child(deferred(
                anchored()
                    .position(place.at)
                    .anchor(place.anchor)
                    .snap_to_window_with_margin(px(8.))
                    .child(action),
            )),
        )
    }

    fn render_preview(
        &self,
        clip: &Clip,
        player: &Player,
        sure: bool,
        saving: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let muted = cx.theme().muted_foreground;
        let playing = player.is_playing();
        let seconds = clip.seconds();
        let position = player.position().min(seconds);
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("play-cut")
                            .ghost()
                            .small()
                            .icon(if playing {
                                gpui_kit::assets::IconName::Pause
                            } else {
                                gpui_kit::assets::IconName::Play
                            })
                            .tooltip(if playing {
                                "Pausar"
                            } else {
                                "Ouvir o corte (Ctrl+Shift+E)"
                            })
                            .on_click(
                                cx.listener(|this, _, window, cx| this.toggle_cut(window, cx)),
                            ),
                    )
                    .child(div().w(px(140.)).px_1().child(
                        Slider::new(&self.cutting.slider).accessibility_label("Posição no corte"),
                    ))
                    .child(div().flex_none().text_xs().text_color(muted).child(format!(
                        "{} / {} s",
                        decimal(position),
                        decimal(seconds)
                    )))
                    .child(
                        Button::new("save-cut")
                            .primary()
                            .small()
                            .label("Salvar")
                            .tooltip("Salvar este corte em um arquivo M4A")
                            .loading(saving)
                            .on_click(cx.listener(|this, _, window, cx| this.save_cut(window, cx))),
                    )
                    .child(self.render_close(cx)),
            )
            .when(!sure, |d| {
                d.child(
                    div()
                        .px_2()
                        .pb_1()
                        .text_xs()
                        .text_color(muted)
                        .child("Confira o começo e o fim: ali o texto difere do que foi dito."),
                )
            })
    }

    fn render_close(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        Button::new("close-cut")
            .ghost()
            .small()
            .icon(IconName::Close)
            .tooltip("Fechar")
            .on_click(cx.listener(|this, _, _, cx| {
                this.cutting.close();
                cx.notify();
            }))
    }
}

/// Nome sugerido para o arquivo: as primeiras palavras do trecho.
fn file_name(text: &str, selection: Range<usize>) -> String {
    // Com as palavras das pontas inteiras, como no corte.
    let from = text[..selection.start].trim_end_matches(|c: char| !c.is_whitespace());
    let after = text[selection.end..].find(char::is_whitespace);
    let to = after.map_or(text.len(), |space| selection.end + space);
    let words: Vec<String> = text[from.len()..to]
        .split_whitespace()
        .map(|word| {
            word.chars()
                .filter(|c| c.is_alphanumeric())
                .collect::<String>()
        })
        .filter(|word| !word.is_empty())
        .take(6)
        .collect();
    let name: String = words.join(" ").chars().take(60).collect();
    format!("Corte - {}.m4a", name.trim())
}

/// O arquivo é sempre M4A. A janela de salvar só confirma a troca do nome que a pessoa viu.
fn with_extension(mut path: PathBuf) -> anyhow::Result<PathBuf> {
    let is_m4a = |path: &Path| {
        path.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("m4a"))
    };
    if !is_m4a(&path) {
        path.as_mut_os_string().push(".m4a");
        anyhow::ensure!(!path.exists(), "{} já existe.", path.display());
    }
    Ok(path)
}

/// "3,9"
fn decimal(seconds: f64) -> String {
    format!("{seconds:.1}").replace('.', ",")
}

#[cfg(test)]
mod tests {
    use super::{PathBuf, file_name, with_extension};

    #[test]
    fn suggests_whole_words() {
        let text = "Ana: \"Bom dia\": gente?\nOi.";
        let name = |part: &str| {
            let at = text.find(part).unwrap();
            file_name(text, at..at + part.len())
        };
        assert_eq!(name("om dia\": ge"), "Corte - Bom dia gente.m4a");
        assert_eq!(name("Oi."), "Corte - Oi.m4a");
    }

    #[test]
    fn always_saves_as_m4a() {
        let saved = |name: &str| with_extension(PathBuf::from(name)).unwrap();
        assert_eq!(saved("nao-existe.M4A"), PathBuf::from("nao-existe.M4A"));
        assert_eq!(saved("nao-existe"), PathBuf::from("nao-existe.m4a"));
        assert_eq!(saved("nao-existe.wav"), PathBuf::from("nao-existe.wav.m4a"));
    }
}
