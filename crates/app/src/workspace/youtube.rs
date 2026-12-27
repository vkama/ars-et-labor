//! O campo para colar o link de um vídeo do YouTube e importar só o áudio dele.

use super::*;
use ars_core::youtube::Video;
use gpui_kit::component::{
    input::{Input, InputState},
    popover::Popover,
};

pub struct LinkField {
    input: Entity<InputState>,
    open: bool,
}

impl LinkField {
    pub fn new(window: &mut Window, cx: &mut Context<Workspace>) -> Self {
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("https://www.youtube.com/watch?v=...")
        });
        cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.import_link(window, cx);
            }
        })
        .detach();
        Self { input, open: false }
    }
}

impl Workspace {
    fn import_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let link = self.link.input.read(cx).value().to_string();
        if link.trim().is_empty() {
            return;
        }
        self.link.open = false;
        self.focus.focus(window, cx);
        match Video::parse(&link) {
            Some(video) => {
                self.link
                    .input
                    .update(cx, |input, cx| input.set_value("", window, cx));
                self.import(vec![Source::YouTube(video)], window, cx);
            }
            None => {
                self.notice = Some("Esse não é o link de um vídeo do YouTube.".into());
                cx.notify();
            }
        }
    }

    pub(super) fn render_link(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let workspace = cx.entity().downgrade();
        let input = self.link.input.clone();
        let muted = cx.theme().muted_foreground;
        let opened = workspace.clone();
        Popover::new("youtube")
            .anchor(Anchor::BottomRight)
            .open(self.link.open)
            .track_focus(&input.read(cx).focus_handle(cx))
            .on_open_change(move |open, _, cx| {
                let _ = opened.update(cx, |this, cx| {
                    this.link.open = *open;
                    cx.notify();
                });
            })
            .trigger(
                Button::new("import-link")
                    .ghost()
                    .small()
                    .icon(gpui_kit::assets::IconName::Link)
                    .tooltip("Importar o áudio de um vídeo do YouTube")
                    .disabled(!self.can_import()),
            )
            .content(move |_, _, _| {
                let workspace = workspace.clone();
                div()
                    .w(px(360.))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child("Link do vídeo no YouTube")
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().flex_1().min_w_0().child(Input::new(&input)))
                            .child(
                                Button::new("fetch-link")
                                    .primary()
                                    .label("Importar")
                                    .on_click(move |_, window, cx| {
                                        let _ = workspace
                                            .update(cx, |this, cx| this.import_link(window, cx));
                                    }),
                            ),
                    )
                    .child(div().text_xs().text_color(muted).child(
                        "Baixa só o áudio, sem o vídeo. Use vídeos seus ou que você possa baixar.",
                    ))
            })
    }
}
