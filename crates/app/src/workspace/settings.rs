//! Tela de configurações: idioma padrão, contas das LLMs e memória de vozes.

use super::*;
use ars_core::{
    llm::Login,
    settings::{Access, Settings},
};
use gpui_kit::component::input::{Input, InputState};

/// O que a tela sabe de cada LLM, na ordem de [`Provider::ALL`].
pub(super) struct Accounts {
    keys: [Entity<InputState>; 3],
    states: [AccountState; 3],
}

#[derive(Default)]
struct AccountState {
    login: Option<Login>,
    has_key: bool,
    models: Vec<String>,
    busy: bool,
    message: Option<String>,
}

fn index(provider: Provider) -> usize {
    let mut all = Provider::ALL.iter();
    all.position(|&p| p == provider).unwrap_or_default()
}

impl Accounts {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Workspace>) -> Self {
        let keys = Provider::ALL.map(|provider| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .masked(true)
                    .placeholder(format!("Cole aqui a chave de API do {}", provider.label()))
            })
        });
        Self {
            keys,
            states: Default::default(),
        }
    }
}

impl Workspace {
    /// Muda as preferências e as salva.
    pub(super) fn edit_settings(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Settings),
    ) {
        change(&mut self.settings);
        let saved = self.settings.save();
        self.report(saved, cx);
        cx.notify();
    }

    pub(super) fn open_settings(&mut self, cx: &mut Context<Self>) {
        self.page = Page::Settings;
        self.notice = None;
        for provider in Provider::ALL {
            self.check_account(provider, cx);
        }
        cx.notify();
    }

    fn check_account(&mut self, provider: Provider, cx: &mut Context<Self>) {
        let work = cx.background_spawn(async move {
            let login = provider.has_cli().then(|| provider.login());
            (login, provider.has_key())
        });
        cx.spawn(async move |this, cx| {
            let (login, key) = work.await;
            let _ = this.update(cx, |this, cx| {
                let state = &mut this.accounts.states[index(provider)];
                state.login = login;
                match key {
                    Ok(has) => state.has_key = has,
                    Err(error) => state.message = Some(format!("{error:#}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn save_key(&mut self, provider: Provider, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.accounts.keys[index(provider)].clone();
        let key = input.read(cx).value().to_string();
        let saved = provider.set_key(&key);
        let state = &mut self.accounts.states[index(provider)];
        state.message = saved.as_ref().err().map(|error| format!("{error:#}"));
        if saved.is_ok() {
            state.has_key = true;
            input.update(cx, |input, cx| input.set_value("", window, cx));
            self.load_models(provider, cx);
        }
        cx.notify();
    }

    fn remove_key(&mut self, provider: Provider, cx: &mut Context<Self>) {
        let removed = provider.remove_key();
        let state = &mut self.accounts.states[index(provider)];
        match removed {
            Ok(()) => {
                *state = AccountState {
                    login: state.login,
                    ..Default::default()
                }
            }
            Err(error) => state.message = Some(format!("{error:#}")),
        }
        cx.notify();
    }

    /// Confere a chave e traz os modelos que ela pode usar.
    fn load_models(&mut self, provider: Provider, cx: &mut Context<Self>) {
        let state = &mut self.accounts.states[index(provider)];
        state.busy = true;
        state.message = None;
        let work = cx.background_spawn(async move { provider.models() });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                let state = &mut this.accounts.states[index(provider)];
                state.busy = false;
                match result {
                    Ok(models) => {
                        state.models = models.clone();
                        let current = &this.settings.account(provider).model;
                        if !current.as_ref().is_some_and(|m| models.contains(m)) {
                            let suggested = provider.suggest(&models);
                            this.edit_settings(cx, |s| s.account_mut(provider).model = suggested);
                        }
                    }
                    Err(error) => state.message = Some(format!("{error:#}")),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn render_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let heading = |title: &'static str, about: &'static str| {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                .child(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(about),
                )
        };
        let languages = Language::ALL.map(|language| {
            Button::new(language.label())
                .ghost()
                .small()
                .label(language.label())
                .selected(language == self.settings.language)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.new_setup.language = language;
                    this.edit_settings(cx, |s| s.language = language);
                }))
        });
        let accounts =
            Provider::ALL.map(|provider| self.render_account(provider, cx).into_any_element());
        div()
            .id("settings")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(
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
                            .text_2xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Configurações"),
                    )
                    .children(self.render_notice(cx))
                    .child(heading(
                        "Idioma padrão",
                        "Vale para projetos novos, inclusive os criados pelo MCP. Cada projeto pode ter o seu.",
                    ))
                    .child(div().flex().flex_wrap().gap_1().children(languages))
                    .child(heading(
                        "Contas das LLMs",
                        "Lapidar envia o texto da transcrição para a LLM escolhida como padrão.",
                    ))
                    .children(accounts)
                    .child(heading(
                        "Vozes",
                        "Guarda uma impressão vocal e um trecho de quem fala, só neste computador, para sugerir nomes.",
                    ))
                    .child(
                        div().child(
                            Switch::new("voices")
                                .label("Lembrar das vozes")
                                .checked(self.settings.remember_voices)
                                .on_change(cx.listener(|this, on: &bool, _, cx| {
                                    let on = *on;
                                    this.edit_settings(cx, |s| s.remember_voices = on)
                                })),
                        ),
                    ),
            )
            .into_any_element()
    }

    fn render_account(&self, provider: Provider, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let state = &self.accounts.states[index(provider)];
        let account = self.settings.account(provider);
        let by_key = account.access == Access::Key || !provider.has_cli();
        let id = |name: &str| SharedString::from(format!("{name}-{}", provider.label()));

        let access = provider.has_cli().then(|| {
            let option = |access: Access, label: &'static str, tooltip: &'static str| {
                Button::new(id(label))
                    .ghost()
                    .small()
                    .label(label)
                    .tooltip(tooltip)
                    .selected(account.access == access)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.edit_settings(cx, |s| s.account_mut(provider).access = access)
                    }))
            };
            div()
                .flex()
                .gap_1()
                .child(option(
                    Access::Cli,
                    "Assinatura",
                    "Usa o seu plano, pelo programa oficial já logado",
                ))
                .child(option(
                    Access::Key,
                    "Chave de API",
                    "Cobrada à parte, por uso",
                ))
        });

        let body = if by_key {
            self.render_key(provider, cx).into_any_element()
        } else {
            let status = match state.login {
                None => "Verificando…",
                Some(Login::Ready) => "Conectado.",
                Some(Login::LoggedOut) => "Instalado, mas sem login.",
                Some(Login::Missing) => match provider {
                    Provider::Claude => "Não encontrei o Claude Code. Instale-o ou use uma chave.",
                    _ => "Não encontrei o Codex. Instale-o ou use uma chave.",
                },
            };
            div()
                .flex()
                .items_center()
                .gap_2()
                .text_sm()
                .child(status)
                .when(state.login == Some(Login::LoggedOut), |d| {
                    d.child(
                        Button::new(id("login"))
                            .primary()
                            .small()
                            .label("Entrar")
                            .tooltip("Abre um terminal; o login segue no navegador")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.report(provider.open_login(), cx);
                            })),
                    )
                })
                .child(
                    Button::new(id("check"))
                        .ghost()
                        .small()
                        .icon(IconName::RefreshCw)
                        .tooltip("Verificar de novo")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.accounts.states[index(provider)].login = None;
                            this.check_account(provider, cx);
                            cx.notify();
                        })),
                )
                .into_any_element()
        };

        let is_default = self.settings.provider == provider;
        div()
            .p_4()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(provider.label()),
                    )
                    .children(access)
                    .child(div().flex_1())
                    .child(
                        Button::new(id("default"))
                            .ghost()
                            .small()
                            .label(if is_default {
                                "Padrão"
                            } else {
                                "Usar como padrão"
                            })
                            .selected(is_default)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.edit_settings(cx, |s| s.provider = provider)
                            })),
                    ),
            )
            .child(body)
            .children(state.message.clone().map(|message| {
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(message)
            }))
    }

    fn render_key(&self, provider: Provider, cx: &mut Context<Self>) -> impl IntoElement {
        let state = &self.accounts.states[index(provider)];
        let id = |name: &str| SharedString::from(format!("{name}-{}", provider.label()));
        if !state.has_key {
            return div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .child(Input::new(&self.accounts.keys[index(provider)])),
                )
                .child(
                    Button::new(id("save"))
                        .primary()
                        .small()
                        .label("Salvar")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.save_key(provider, window, cx)
                        })),
                )
                .child(
                    Button::new(id("page"))
                        .ghost()
                        .small()
                        .label("Criar chave")
                        .tooltip("Abre a página de chaves no navegador")
                        .on_click(move |_, _, cx| cx.open_url(provider.keys_page())),
                );
        }
        let model = self.settings.account(provider).model.clone();
        let label = model.clone().unwrap_or("Escolher modelo".into());
        let models = state.models.clone();
        let workspace = cx.entity().downgrade();
        let picker = Button::new(id("model")).ghost().small().label(label);
        let picker = if models.is_empty() {
            picker
                .loading(state.busy)
                .tooltip("Buscar os modelos disponíveis")
                .on_click(cx.listener(move |this, _, _, cx| this.load_models(provider, cx)))
                .into_any_element()
        } else {
            picker
                .dropdown_caret(true)
                .dropdown_menu(move |menu, _, _| {
                    models
                        .iter()
                        .cloned()
                        .fold(menu.scrollable(true), |menu, name| {
                            let workspace = workspace.clone();
                            let checked = model.as_ref() == Some(&name);
                            menu.item(PopupMenuItem::new(name.clone()).checked(checked).on_click(
                                move |_, _, cx| {
                                    let _ = workspace.update(cx, |this, cx| {
                                        this.edit_settings(cx, |s| {
                                            s.account_mut(provider).model = Some(name.clone())
                                        })
                                    });
                                },
                            ))
                        })
                })
                .into_any_element()
        };
        div()
            .flex()
            .items_center()
            .gap_2()
            .text_sm()
            .child("Chave salva no cofre de senhas do sistema.")
            .child(div().flex_1())
            .child(picker)
            .child(
                Button::new(id("remove"))
                    .ghost()
                    .small()
                    .label("Remover chave")
                    .on_click(cx.listener(move |this, _, _, cx| this.remove_key(provider, cx))),
            )
    }
}
