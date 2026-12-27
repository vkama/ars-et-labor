//! Versões novas: procurar, baixar, instalar e contar o que mudou.

use super::*;
use ars_core::update::{self, Notes, Release};
use gpui_kit::component::text::TextView;

const CHECK_EVERY: Duration = Duration::from_secs(6 * 60 * 60);

#[derive(Clone, PartialEq)]
enum State {
    /// Ainda não procurou.
    Idle,
    Checking,
    Latest,
    /// Esta cópia não veio do instalador: resta indicar a página.
    Available(Release),
    Downloading(Release, f32),
    /// Instalador baixado e conferido, esperando um clique.
    Ready(Release, PathBuf),
    Failed(String),
}

pub(super) struct Updates {
    state: State,
    /// O que a página de novidades mostra.
    news: Vec<Notes>,
    /// Aberta porque o app acabou de ser atualizado, e não a pedido.
    just_updated: bool,
    _watch: Option<Task<()>>,
}

impl Updates {
    /// `is_new`: a pessoa nunca usou o app neste computador.
    pub(super) fn new(is_new: bool) -> Self {
        let news = update::unseen_notes(is_new);
        Self {
            state: State::Idle,
            just_updated: !news.is_empty(),
            news,
            _watch: None,
        }
    }

    pub(super) fn first_page(&self) -> Page {
        match self.just_updated {
            true => Page::News,
            false => Page::Projects,
        }
    }

    /// O instalador reabriu o app sem conseguir atualizá-lo.
    pub(super) fn failure() -> Option<String> {
        (std::env::args().nth(1).as_deref() == Some(update::FAILED)).then(|| {
            "A atualização não foi concluída, e o app continua na versão de antes. Tente de novo, \
             ou baixe o instalador em Configurações."
                .into()
        })
    }
}

impl Workspace {
    /// Procura versões novas de tempos em tempos, se a pessoa deixar.
    pub(super) fn watch_updates(&mut self, cx: &mut Context<Self>) {
        cx.background_spawn(async { update::clean_up() }).detach();
        if !update::can_install() {
            return;
        }
        self.updates._watch = Some(cx.spawn(async move |this, cx| {
            loop {
                let looked = this.update(cx, |this, cx| {
                    if this.settings.check_updates {
                        this.look_for_update(false, cx);
                    }
                });
                if looked.is_err() {
                    break;
                }
                cx.background_executor().timer(CHECK_EVERY).await;
            }
        }));
    }

    /// `asked`: a pessoa clicou para procurar, então um erro interessa a ela.
    fn look_for_update(&mut self, asked: bool, cx: &mut Context<Self>) {
        let state = &self.updates.state;
        if matches!(
            state,
            State::Checking | State::Downloading(..) | State::Ready(..)
        ) {
            return;
        }
        self.updates.state = State::Checking;
        cx.notify();
        let work = cx.background_spawn(async { update::check() });
        cx.spawn(async move |this, cx| {
            let found = work.await;
            let _ = this.update(cx, |this, cx| {
                this.updates.state = match found {
                    Ok(None) => State::Latest,
                    Ok(Some(release)) if update::can_install() => {
                        this.download_update(release.clone(), asked, cx);
                        State::Downloading(release, 0.0)
                    }
                    Ok(Some(release)) => State::Available(release),
                    Err(error) => failed(error, asked),
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn download_update(&mut self, release: Release, asked: bool, cx: &mut Context<Self>) {
        let (tx, rx) = async_channel::unbounded();
        let wanted = release.clone();
        let work = cx.background_spawn(async move {
            wanted.download(|done| {
                let _ = tx.try_send(done);
            })
        });
        cx.spawn(async move |this, cx| {
            while let Ok(done) = rx.recv().await {
                let _ = this.update(cx, |this, cx| {
                    this.updates.state = State::Downloading(release.clone(), done);
                    cx.notify();
                });
            }
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.updates.state = match result {
                    Ok(installer) => State::Ready(release, installer),
                    Err(error) => failed(error, asked),
                };
                cx.notify();
            });
        })
        .detach();
    }

    /// Fecha o app para o instalador trocar os arquivos; ele abre de novo no fim.
    fn install_update(&mut self, cx: &mut Context<Self>) {
        let State::Ready(_, installer) = &self.updates.state else {
            return;
        };
        let installer = installer.clone();
        // Fechar no meio de um download de modelo o faria recomeçar do zero.
        let fetching = self.reviewer.is_some() || matches!(self.phase, Phase::Loading(Some(_)));
        if self.is_working() || fetching {
            self.notice =
                Some("Espere o trabalho em andamento terminar para atualizar o app.".into());
            cx.notify();
            return;
        }
        self.notice = None;
        self.flush(cx);
        self.save_preferences(cx);
        if self.notice.is_some() {
            return; // algo não foi salvo: fechar agora perderia o texto
        }
        match update::install(&installer) {
            Ok(()) => cx.quit(),
            Err(error) => {
                // O arquivo pode ter sumido ou sido bloqueado; procurar de novo o recupera.
                self.notice = Some(format!("{error:#}"));
                self.updates.state = State::Failed(format!("{error:#}"));
                cx.notify();
            }
        }
    }

    fn open_news(&mut self, cx: &mut Context<Self>) {
        self.updates.news = update::all_notes();
        self.updates.just_updated = false;
        self.page = Page::News;
        cx.notify();
    }

    /// Na barra de título, só quando a versão nova já pode ser instalada.
    pub(super) fn render_update(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let State::Ready(release, _) = &self.updates.state else {
            return None;
        };
        // `occlude` pelo mesmo motivo do interruptor do MCP.
        Some(
            div().occlude().ml_4().child(
                Button::new("update")
                    .primary()
                    .xsmall()
                    .label(format!("Atualizar para {}", release.version))
                    .tooltip("Fecha o app, instala a versão nova e abre de novo")
                    .on_click(cx.listener(|this, _, _, cx| this.install_update(cx))),
            ),
        )
    }

    /// Situação e botões, para a tela de configurações.
    pub(super) fn render_update_status(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let state = &self.updates.state;
        let status = match state {
            State::Idle => None,
            State::Checking => Some("Procurando…".into()),
            State::Latest => Some("É a versão mais nova.".into()),
            State::Available(release) => {
                Some(format!("A versão {} está disponível.", release.version))
            }
            State::Downloading(release, done) => Some(format!(
                "Baixando a versão {}: {:.0}%",
                release.version,
                done * 100.
            )),
            State::Ready(release, _) => Some(format!(
                "A versão {} está pronta para instalar.",
                release.version
            )),
            State::Failed(error) => Some(format!("Erro: {error}.")),
        };
        let muted = cx.theme().muted_foreground;
        let busy = matches!(state, State::Checking | State::Downloading(..));
        let main = match state {
            State::Ready(..) => Button::new("update-now")
                .primary()
                .label("Atualizar e reabrir")
                .on_click(cx.listener(|this, _, _, cx| this.install_update(cx))),
            _ => Button::new("update-check")
                .outline()
                .label("Procurar agora")
                .disabled(busy)
                .on_click(cx.listener(|this, _, _, cx| this.look_for_update(true, cx))),
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_sm()
                    .child(format!("Versão {}", update::current())),
            )
            .children(status.map(|text: String| div().text_sm().text_color(muted).child(text)))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(main.small())
                    .child(
                        Button::new("update-page")
                            .ghost()
                            .small()
                            .label("Abrir página de versões")
                            .on_click(|_, _, cx| cx.open_url(update::PAGE)),
                    )
                    .child(
                        Button::new("news")
                            .ghost()
                            .small()
                            .label("Ver novidades")
                            .on_click(cx.listener(|this, _, _, cx| this.open_news(cx))),
                    ),
            )
    }

    pub(super) fn render_news(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let just_updated = self.updates.just_updated;
        let page =
            div()
                .w_full()
                .max_w(PAGE_WIDTH)
                .mx_auto()
                .p_6()
                .flex()
                .flex_col()
                .gap_6()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_2xl()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("Novidades"),
                        )
                        .when(just_updated, |d| {
                            d.child(div().text_color(theme.muted_foreground).child(format!(
                                "O app agora está na versão {}.",
                                update::current()
                            )))
                        }),
                )
                .children(self.updates.news.iter().map(|notes| {
                    div()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .p_4()
                        .rounded(theme.radius)
                        .border_1()
                        .border_color(theme.border)
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(notes.title))
                        .child(TextView::markdown(
                            SharedString::from(format!("news-{}", notes.version)),
                            notes.text,
                        ))
                }))
                .child(
                    div().flex().child(
                        Button::new("news-close")
                            .primary()
                            .label(if just_updated { "Continuar" } else { "Fechar" })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.page = Page::Projects;
                                cx.notify();
                            })),
                    ),
                );
        div()
            .id("news-page")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(page)
            .into_any_element()
    }
}

/// Uma busca automática que falha, como sem internet, não incomoda ninguém.
fn failed(error: anyhow::Error, asked: bool) -> State {
    match asked {
        true => State::Failed(format!("{error:#}")),
        false => State::Idle,
    }
}
