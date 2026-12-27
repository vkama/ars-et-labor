//! Ouvir a gravação do projeto aberto, com a palavra que está sendo dita marcada no texto.
//!
//! O texto continua no editor: dá para corrigir enquanto ouve.

use super::*;
use ars_core::{
    conversation::Word,
    player::Player,
    timing::{self, Spot},
};
use gpui_kit::{
    base::input::TextDecoration,
    component::slider::{Slider, SliderEvent, SliderState},
};
use std::{
    ops::Range,
    sync::atomic::{AtomicBool, Ordering},
};

const SPEEDS: [f32; 9] = [0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0];
/// Quanto os botões de voltar e avançar andam, em segundos.
const JUMP: f64 = 5.0;

pub(super) struct Listening {
    /// Gravações do projeto aberto; se mudarem, começa de novo.
    audios: Vec<PathBuf>,
    /// Só existe depois do primeiro play.
    player: Option<Player>,
    slider: Entity<SliderState>,
    speed: f32,
    words: Words,
    /// Palavras ouvidas até agora, com horário contado do início do projeto.
    heard: Vec<Word>,
    /// Palavras do texto na tela, com horário.
    spots: Vec<Spot>,
    /// O texto, ou o que foi ouvido, mudou desde que `spots` foi calculado.
    stale: bool,
    current: Option<usize>,
    /// Rola o texto junto. A pessoa rolar por conta própria desliga.
    following: bool,
    /// Interrompe a busca dos horários.
    cancel: Arc<AtomicBool>,
    ticking: bool,
}

/// Preparo dos horários das palavras.
#[derive(Clone, Copy, PartialEq)]
enum Words {
    Missing,
    /// Fração do áudio já ouvida.
    Finding(f32),
    Ready,
}

impl Listening {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Workspace>) -> Self {
        let slider = cx.new(|_| SliderState::new().min(0.).max(1.).step(1.));
        cx.subscribe_in(
            &slider,
            window,
            |this, _, event: &SliderEvent, window, cx| {
                if let SliderEvent::Change(value) = event {
                    this.seek(f64::from(value.end()), window, cx);
                }
            },
        )
        .detach();
        Self {
            audios: Vec::new(),
            player: None,
            slider,
            speed: 1.0,
            words: Words::Missing,
            heard: Vec::new(),
            spots: Vec::new(),
            stale: false,
            current: None,
            following: true,
            cancel: Arc::default(),
            ticking: false,
        }
    }

    pub(super) fn text_changed(&mut self) {
        self.stale = true;
    }

    pub(super) fn stop_following(&mut self) {
        self.following = false;
    }

    pub(super) fn pause(&self) {
        if let Some(player) = &self.player {
            player.pause();
        }
    }

    fn is_playing(&self) -> bool {
        self.player.as_ref().is_some_and(Player::is_playing)
    }

    fn position(&self) -> f64 {
        self.player.as_ref().map_or(0.0, Player::position)
    }
}

impl Workspace {
    /// Chamado quando o texto da tela é trocado, talvez pelo de outro projeto.
    pub(super) fn sync_listening(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cutting.close();
        let audios = self.current.as_ref().map(Project::audios);
        if audios.unwrap_or_default() != self.listening.audios {
            self.stop_listening(window, cx);
        }
        self.listening.stale = true;
        self.listening.current = None;
        self.listening.following = true;
        self.mark_word(window, cx);
    }

    /// Para e esquece a gravação que estava aberta.
    pub(super) fn stop_listening(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cutting.close();
        let audios = self.current.as_ref().map(Project::audios);
        let seconds = self.current.as_ref().map_or(1.0, Project::seconds);
        let listening = &mut self.listening;
        listening.cancel.store(true, Ordering::Relaxed);
        listening.cancel = Arc::default();
        listening.audios = audios.unwrap_or_default();
        listening.player = None;
        listening.words = Words::Missing;
        listening.heard.clear();
        listening.spots.clear();
        listening.slider.update(cx, |slider, cx| {
            slider.set_max(seconds.max(1.0), window, cx);
            slider.set_value(0., window, cx);
        });
        self.set_mark(None, cx);
    }

    fn open_player(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.listening.player.is_some() {
            return true;
        }
        if self.is_busy() || self.listening.audios.is_empty() {
            return false;
        }
        let opened = Player::open(&self.listening.audios);
        let Some(player) = self.report(opened, cx) else {
            return false;
        };
        player.set_speed(self.listening.speed);
        let length = player.length() as f32;
        self.listening.slider.update(cx, |slider, cx| {
            slider.set_max(length.max(1.0), window, cx);
        });
        self.listening.player = Some(player);
        self.find_words(window, cx);
        true
    }

    pub(super) fn toggle_playback(
        &mut self,
        _: &TogglePlayback,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.page != Page::Projects || self.is_busy() {
            return;
        }
        if self.listening.is_playing() {
            self.listening.pause();
        } else {
            self.start_playing(window, cx);
        }
        cx.notify();
    }

    fn start_playing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open_player(window, cx) {
            return;
        }
        self.voices.stop();
        self.cutting.pause();
        self.listening.following = true;
        if let Some(player) = &self.listening.player {
            player.play();
        }
        self.tick(window, cx);
    }

    /// Volta um pouco e toca, para conferir o que acabou de passar.
    pub(super) fn listen_again(
        &mut self,
        _: &ListenAgain,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.page != Page::Projects || self.is_busy() {
            return;
        }
        self.seek(self.listening.position() - JUMP, window, cx);
        if !self.listening.is_playing() {
            self.start_playing(window, cx);
        }
    }

    fn seek(&mut self, seconds: f64, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open_player(window, cx) {
            return;
        }
        if let Some(player) = &self.listening.player {
            player.seek(seconds);
        }
        self.listening.following = true;
        self.show_position(window, cx);
        cx.notify();
    }

    /// Um clique numa palavra leva o áudio até ela. Selecionar um trecho não.
    pub(super) fn listen_from_cursor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.listening.player.is_none() || self.is_busy() {
            return;
        }
        let selected = self.editor.read(cx).selected_range();
        if !selected.is_empty() {
            return;
        }
        self.locate_words(cx);
        let spots = &self.listening.spots;
        let clicked = spots
            .iter()
            .find(|s| s.range.start <= selected.start && selected.start <= s.range.end);
        if let Some(at) = clicked.map(|spot| spot.at) {
            self.seek(f64::from(at), window, cx);
        }
    }

    fn set_speed(&mut self, speed: f32, cx: &mut Context<Self>) {
        self.listening.speed = speed;
        if let Some(player) = &self.listening.player {
            player.set_speed(speed);
        }
        cx.notify();
    }

    /// Acompanha o áudio enquanto ele toca, ou enquanto os horários são preparados.
    pub(super) fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.listening.ticking, true) {
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(40))
                    .await;
                let more = this.update_in(cx, |this, window, cx| {
                    this.on_tick(window, cx);
                    this.listening.ticking =
                        this.listening.is_playing() || this.cutting.is_playing();
                    this.listening.ticking
                });
                if !more.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
    }

    fn on_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let error = self.listening.player.as_ref().and_then(Player::take_error);
        if let Some(error) = error.or_else(|| self.cutting.take_error()) {
            self.notice = Some(error);
        }
        if self.microphone_open() || self.page != Page::Projects || self.is_busy() {
            self.listening.pause();
            self.cutting.pause();
        }
        // O modelo pode ter acabado de carregar.
        if self.listening.words == Words::Missing && self.engine.is_some() {
            self.find_words(window, cx);
        }
        self.show_position(window, cx);
        self.show_cut_position(window, cx);
        cx.notify();
    }

    /// Um microfone aberto por um cliente MCP gravaria o que está tocando.
    pub(super) fn microphone_open(&self) -> bool {
        self.mcp_clients
            .iter()
            .filter_map(|client| client.live.as_ref())
            .any(|live| live.kind == Kind::Recording)
    }

    fn show_position(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let position = self.listening.position() as f32;
        self.listening.slider.update(cx, |slider, cx| {
            slider.set_value(position, window, cx);
        });
        self.mark_word(window, cx);
    }

    // --- Palavras ---------------------------------------------------------------------------

    /// Na primeira vez que um áudio toca, o modelo ao vivo o ouve para marcar o tempo. É mais
    /// rápido que tocar, então as palavras vão aparecendo à frente.
    fn find_words(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(player) = &self.listening.player else {
            return;
        };
        let starts = player.starts().to_vec();
        let length = player.length() as f32;
        let audios = self.listening.audios.clone();
        let engine = self.engine.clone();
        let has_engine = engine.is_some();
        let cancel = self.listening.cancel.clone();
        let cancelled = cancel.clone();
        self.listening.words = Words::Finding(0.0);
        let (tx, rx) = async_channel::unbounded();
        let work = cx.background_spawn(async move {
            let mut heard: Vec<Word> = Vec::new();
            for (audio, start) in audios.iter().zip(starts) {
                let start = start as f32;
                let shift = |words: &[Word]| -> Vec<Word> {
                    let word = |w: &Word| Word {
                        text: w.text.clone(),
                        at: w.at + start,
                    };
                    words.iter().map(word).collect()
                };
                let found = timing::listen(audio, engine.as_deref(), |words, _| {
                    let done = words.last().map_or(start, |w| w.at + start) / length.max(1.0);
                    let _ = tx.try_send(([&heard[..], &shift(words)].concat(), done));
                    !cancel.load(Ordering::Relaxed)
                })?;
                match found {
                    Some(words) => heard.extend(shift(&words)),
                    None => return Ok(None),
                }
            }
            anyhow::Ok(Some(heard))
        });
        cx.spawn_in(window, async move |this, cx| {
            while let Ok((heard, done)) = rx.recv().await {
                let _ = this.update_in(cx, |this, window, cx| {
                    if !cancelled.load(Ordering::Relaxed) {
                        this.listening.words = Words::Finding(done.min(1.0));
                        this.listening.heard = heard;
                        this.listening.stale = true;
                        this.mark_word(window, cx);
                        cx.notify();
                    }
                });
            }
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if cancelled.load(Ordering::Relaxed) {
                    return;
                }
                this.listening.words = match result {
                    Ok(Some(heard)) => {
                        this.listening.heard = heard;
                        this.listening.stale = true;
                        Words::Ready
                    }
                    // Sem modelo ainda: tenta de novo quando ele carregar.
                    Ok(None) if !has_engine => Words::Missing,
                    Ok(None) => Words::Ready,
                    Err(error) => {
                        this.notice = Some(format!("{error:#}"));
                        Words::Ready
                    }
                };
                this.mark_word(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Alinha o texto da tela ao que foi ouvido, se algo mudou.
    fn locate_words(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.listening.stale) {
            let text = self.editor.read(cx).value();
            let heard = &self.listening.heard;
            self.listening.spots = match self.listening.words {
                Words::Finding(_) => timing::locate_start(&text, heard),
                _ => timing::locate(&text, heard),
            };
        }
    }

    fn mark_word(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let was_stale = self.listening.stale;
        self.locate_words(cx);
        let position = self.listening.position() as f32;
        let current = match self.listening.player {
            Some(_) => timing::spot_at(&self.listening.spots, position),
            None => None,
        };
        if current != self.listening.current || was_stale {
            self.listening.current = current;
            let range = current.map(|i| self.listening.spots[i].range.clone());
            self.set_mark(range, cx);
        }
        self.keep_in_view(window, cx);
    }

    fn set_mark(&mut self, range: Option<Range<usize>>, cx: &mut Context<Self>) {
        let theme = cx.theme();
        let style = HighlightStyle {
            color: Some(theme.primary_foreground),
            background_color: Some(theme.primary),
            ..Default::default()
        };
        let marks = range.map(|range| TextDecoration::new(range, style));
        self.editor.update(cx, |editor, cx| {
            editor.set_decorations(marks.into_iter().collect(), cx)
        });
    }

    /// Rola o texto para a palavra marcada não sair da tela.
    fn keep_in_view(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let listening = &mut self.listening;
        let Some(spot) = listening.current.and_then(|i| listening.spots.get(i)) else {
            return;
        };
        let editor = self.editor.read(cx);
        let view = editor.input_bounds();
        let height = f32::from(view.size.height);
        if height <= 0.0 {
            return;
        }
        let word = editor.range_to_bounds(&spot.range);
        let top = word.map(|word| f32::from(word.origin.y - view.origin.y));
        let visible = top.is_some_and(|top| (0.0..height).contains(&top));
        if visible {
            listening.following = true;
        }
        let comfortable = top.is_some_and(|top| (0.0..height * 0.75).contains(&top));
        if comfortable || !listening.following {
            return;
        }
        let scroll = editor.scroll_y_f64();
        let wanted = match top {
            Some(top) => scroll - f64::from(top - height * 0.25),
            // Longe da tela: chega perto, e a próxima passada acerta.
            None => {
                let share = spot.range.start as f64 / editor.value().len().max(1) as f64;
                -(share * editor.content_height_f64() - f64::from(height) * 0.25)
            }
        };
        let lowest = (editor.content_height_f64() - f64::from(height)).max(0.0);
        let wanted = wanted.clamp(-lowest, 0.0);
        if (wanted - scroll).abs() > 1.0 {
            self.editor
                .update(cx, |editor, cx| editor.set_scroll_y_f64(wanted, cx));
        }
    }

    // --- Desenho ----------------------------------------------------------------------------

    pub(super) fn render_player(
        &self,
        project: &Project,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let listening = &self.listening;
        if listening.audios.is_empty() {
            return None;
        }
        let theme = cx.theme().clone();
        let playing = listening.is_playing();
        let length = match &listening.player {
            Some(player) => player.length(),
            None => f64::from(project.seconds()),
        };
        let hint: Option<SharedString> = match listening.words {
            _ if listening.player.is_none() || !project.has(Stage::Transcript) => None,
            Words::Missing => Some("As palavras serão marcadas quando o modelo carregar.".into()),
            Words::Ready if listening.spots.is_empty() => Some(
                match self.stage {
                    Stage::Transcript => {
                        "Este texto difere demais do áudio para marcar as palavras. Se a transcrição saiu errada, use ↻."
                    }
                    _ => "Este texto não segue o áudio. Para ver as palavras, abra Transcrição.",
                }
                .into(),
            ),
            Words::Finding(_) | Words::Ready => None,
        };
        // Dentro da barra, para o texto não descer e subir de novo.
        let finding = match listening.words {
            Words::Finding(done) if project.has(Stage::Transcript) => Some(done),
            _ => None,
        };
        let jump = |id: &'static str, icon, tooltip: &'static str, by: f64| {
            Button::new(id)
                .ghost()
                .small()
                .icon(icon)
                .tooltip(tooltip)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.seek(this.listening.position() + by, window, cx)
                }))
        };
        Some(
            div()
                .flex_none()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_2()
                        .py_1()
                        .rounded(theme.radius)
                        .border_1()
                        .border_color(theme.border)
                        .child(
                            Button::new("listen")
                                .ghost()
                                .small()
                                .icon(if playing {
                                    gpui_kit::assets::IconName::Pause
                                } else {
                                    gpui_kit::assets::IconName::Play
                                })
                                .tooltip(if playing {
                                    "Pausar (Ctrl+Espaço)"
                                } else {
                                    "Ouvir a gravação (Ctrl+Espaço)"
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.toggle_playback(&TogglePlayback, window, cx)
                                })),
                        )
                        .child(jump(
                            "back",
                            gpui_kit::assets::IconName::RotateCcw,
                            "Voltar 5 segundos (Ctrl+Shift+Espaço volta e toca)",
                            -JUMP,
                        ))
                        .child(jump(
                            "forward",
                            gpui_kit::assets::IconName::RotateCw,
                            "Avançar 5 segundos",
                            JUMP,
                        ))
                        .child(
                            div().flex_1().min_w_0().px_2().child(
                                Slider::new(&listening.slider)
                                    .accessibility_label("Posição na gravação"),
                            ),
                        )
                        .children(finding.map(|done| {
                            div()
                                .flex_none()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(format!("Localizando palavras… {:.0}%", done * 100.))
                        }))
                        .child(
                            div()
                                .flex_none()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(format!(
                                    "{} / {}",
                                    clock(listening.position()),
                                    clock(length)
                                )),
                        )
                        .child(self.render_speed(cx)),
                )
                .children(hint.map(|hint| {
                    div()
                        .px_2()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(hint)
                })),
        )
    }

    fn render_speed(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let current = self.listening.speed;
        let workspace = cx.entity().downgrade();
        Button::new("speed")
            .ghost()
            .small()
            .label(speed_label(current))
            .tooltip("Velocidade; o tom da voz não muda")
            .dropdown_caret(true)
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                SPEEDS.into_iter().fold(menu, |menu, speed| {
                    let workspace = workspace.clone();
                    menu.item(
                        PopupMenuItem::new(speed_label(speed))
                            .checked(speed == current)
                            .on_click(move |_, _, cx| {
                                let _ = workspace.update(cx, |this, cx| this.set_speed(speed, cx));
                            }),
                    )
                })
            })
    }
}

/// "1,25×"
fn speed_label(speed: f32) -> String {
    format!("{speed}×").replace('.', ",")
}

/// "03:05", ou "1:03:05" a partir de uma hora.
fn clock(seconds: f64) -> String {
    let s = seconds.max(0.0) as u64;
    match s / 3600 {
        0 => format!("{:02}:{:02}", s / 60, s % 60),
        hours => format!("{hours}:{:02}:{:02}", s / 60 % 60, s % 60),
    }
}

#[cfg(test)]
mod tests {
    use super::{clock, speed_label};

    #[test]
    fn labels() {
        assert_eq!(speed_label(1.0), "1×");
        assert_eq!(speed_label(0.75), "0,75×");
        assert_eq!(clock(65.9), "01:05");
        assert_eq!(clock(3_785.0), "1:03:05");
    }
}
