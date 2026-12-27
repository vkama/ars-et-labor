//! Tela de configurações: idioma padrão, contas das LLMs e memória de vozes.

use super::*;
use ars_core::{
    llm::Login,
    settings::{Access, Appearance, Microphone, Settings},
    voices::Recognition,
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

/// Campos de texto e listas da tela.
pub(super) struct Preferences {
    vocabulary: Entity<TextareaState>,
    instructions: Entity<TextareaState>,
    microphones: Vec<Microphone>,
    /// Texto digitado ainda não salvo.
    unsaved: Option<Task<()>>,
    _subscriptions: [Subscription; 2],
}

impl Preferences {
    pub(super) fn new(
        settings: &Settings,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Self {
        let mut field = |text: &str, hint: &'static str| {
            let text = text.to_owned();
            cx.new(|cx| {
                let mut state = TextareaState::new(window, cx)
                    .soft_wrap(true)
                    .placeholder(hint);
                state.set_value(text, window, cx);
                state
            })
        };
        let vocabulary = field(
            &settings.vocabulary,
            "Um por linha: Ars et Labor, João Quinteiro…",
        );
        let instructions = field(
            &settings.instructions,
            "Por exemplo: tom mais formal, sem gírias.",
        );
        let subscriptions = [&vocabulary, &instructions].map(|field| {
            cx.subscribe(field, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.preferences.unsaved = Some(cx.spawn(async move |this, cx| {
                        let pause = Duration::from_millis(500);
                        cx.background_executor().timer(pause).await;
                        let _ = this.update(cx, |this, cx| this.save_preferences(cx));
                    }));
                }
            })
        });
        Self {
            vocabulary,
            instructions,
            microphones: Vec::new(),
            unsaved: None,
            _subscriptions: subscriptions,
        }
    }
}

impl Workspace {
    /// Salva o que foi digitado, se houver algo novo.
    pub(super) fn save_preferences(&mut self, cx: &mut Context<Self>) {
        if self.preferences.unsaved.take().is_none() {
            return;
        }
        let vocabulary = self.preferences.vocabulary.read(cx).value().to_string();
        let instructions = self.preferences.instructions.read(cx).value().to_string();
        self.edit_settings(cx, |s| {
            s.vocabulary = vocabulary;
            s.instructions = instructions;
        });
    }

    fn list_microphones(&mut self, cx: &mut Context<Self>) {
        let work = cx.background_spawn(async { ars_core::audio::microphones() });
        cx.spawn(async move |this, cx| {
            let found = work.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(microphones) = this.report(found, cx) {
                    this.preferences.microphones = microphones;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Troca a pasta dos projetos. Nada é movido.
    fn choose_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Usar esta pasta".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(chosen) = chosen.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                if let Some(Some(paths)) = this.report(chosen, cx)
                    && let Some(folder) = paths.into_iter().next()
                {
                    this.use_folder(Some(folder), window, cx);
                }
            });
        })
        .detach();
    }

    fn use_folder(&mut self, folder: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_working() {
            self.notice =
                Some("Espere o trabalho em andamento terminar para trocar a pasta.".into());
            cx.notify();
            return;
        }
        self.notice = None;
        self.show(None, Stage::Transcript, window, cx); // salva o texto aberto
        self.edit_settings(cx, |s| s.folder = folder);
        if let Some(root) = self.report(project::default_root(), cx) {
            self.root = root;
            self.projects = project::list(&self.root);
        }
        cx.notify();
    }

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
        self.list_microphones(cx);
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

    /// Opções lado a lado, com a atual marcada.
    fn render_choices<T: Copy + PartialEq + 'static>(
        &self,
        options: impl IntoIterator<Item = (T, &'static str)>,
        current: T,
        cx: &mut Context<Self>,
        choose: impl Fn(&mut Self, T, &mut Window, &mut Context<Self>) + Clone + 'static,
    ) -> Div {
        let options = options.into_iter().map(|(value, label)| {
            let choose = choose.clone();
            Button::new(label)
                .ghost()
                .small()
                .label(label)
                .selected(value == current)
                .on_click(cx.listener(move |this, _, window, cx| choose(this, value, window, cx)))
        });
        let options: Vec<_> = options.collect();
        div().flex().flex_wrap().gap_1().children(options)
    }

    fn render_microphone(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        const USUAL: &str = "Padrão do sistema";
        let current = self.settings.microphone.clone();
        let label = match &current {
            None => USUAL.to_owned(),
            Some(chosen)
                if self
                    .preferences
                    .microphones
                    .iter()
                    .any(|m| m.id == chosen.id) =>
            {
                chosen.name.clone()
            }
            Some(chosen) => format!("{} (desconectado: usa o padrão)", chosen.name),
        };
        let microphones = self.preferences.microphones.clone();
        let workspace = cx.entity().downgrade();
        Button::new("microphone")
            .outline()
            .small()
            .label(label)
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                let choices = std::iter::once(None).chain(microphones.iter().cloned().map(Some));
                choices.fold(menu, |menu, choice| {
                    let workspace = workspace.clone();
                    let name = choice.as_ref().map_or(USUAL.into(), |m| m.name.clone());
                    let id = |m: &Option<Microphone>| m.as_ref().map(|m| m.id.clone());
                    menu.item(
                        PopupMenuItem::new(name)
                            .checked(id(&choice) == id(&current))
                            .on_click(move |_, _, cx| {
                                let choice = choice.clone();
                                let _ = workspace.update(cx, |this, cx| {
                                    this.edit_settings(cx, |s| s.microphone = choice)
                                });
                            }),
                    )
                })
            })
    }

    pub(super) fn render_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let title = |title: &'static str| div().font_weight(FontWeight::SEMIBOLD).child(title);
        let about = |text: &'static str| {
            div()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(text)
        };
        let section = || div().flex().flex_col().gap_2();

        let languages = self.render_choices(
            Language::ALL.map(|l| (l, l.label())),
            self.settings.language,
            cx,
            |this, language, _, cx| {
                this.new_setup.language = language;
                this.edit_settings(cx, |s| s.language = language);
            },
        );
        let modes = self.render_choices(
            Mode::ALL.map(|m| (m, m.label())),
            self.settings.mode,
            cx,
            |this, mode, _, cx| {
                this.new_setup.mode = mode;
                this.edit_settings(cx, |s| s.mode = mode);
            },
        );
        let recognition = self.render_choices(
            Recognition::ALL.map(|r| (r, r.label())),
            self.settings.recognition,
            cx,
            |this, how, _, cx| this.edit_settings(cx, |s| s.recognition = how),
        );
        let appearance = self.render_choices(
            Appearance::ALL.map(|a| (a, a.label())),
            self.settings.appearance,
            cx,
            |this, appearance, window, cx| {
                this.edit_settings(cx, |s| s.appearance = appearance);
                theme::choose(appearance, window, cx);
            },
        );
        let accounts =
            Provider::ALL.map(|provider| self.render_account(provider, cx).into_any_element());
        let switch = |id: &'static str, label: &'static str, on: bool| {
            Switch::new(id).label(label).checked(on)
        };
        let text = |state: &Entity<TextareaState>| Textarea::new(state).h(px(96.));

        let page = div()
            .w_full()
            .max_w(PAGE_WIDTH)
            .mx_auto()
            .p_6()
            .flex()
            .flex_col()
            .gap_8()
            .child(
                div()
                    .text_2xl()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Configurações"),
            )
            .children(self.render_notice(cx))
            .child(
                section()
                    .child(title("Projetos novos"))
                    .child(about(
                        "Idioma e modo iniciais, inclusive dos projetos criados pelo MCP. Cada projeto pode ter os seus.",
                    ))
                    .child(languages)
                    .child(modes),
            )
            .child(
                section()
                    .child(title("Microfone"))
                    .child(about("Vale a partir da próxima gravação."))
                    .child(div().child(self.render_microphone(cx)))
                    .child(
                        div().child(
                            switch(
                                "mcp-microphone",
                                "O MCP pode gravar",
                                self.settings.mcp_microphone,
                            )
                            .on_change(cx.listener(|this, on: &bool, _, cx| {
                                let on = *on;
                                this.edit_settings(cx, |s| s.mcp_microphone = on)
                            })),
                        ),
                    ),
            )
            .child(
                section()
                    .child(title("Contas das LLMs"))
                    .child(about(
                        "Lapidar envia o texto da transcrição para a LLM escolhida como padrão.",
                    ))
                    .children(accounts),
            )
            .child(
                section()
                    .child(title("Lapidar"))
                    .child(about(
                        "Vocabulário: nomes, siglas e termos que a LLM deve escrever certo.",
                    ))
                    .child(text(&self.preferences.vocabulary))
                    .child(about(
                        "Instruções: o seu estilo. Elas não mudam o que foi dito.",
                    ))
                    .child(text(&self.preferences.instructions))
                    .child(
                        div().child(
                            switch(
                                "polish-on-stop",
                                "Lapidar sozinho ao parar uma gravação",
                                self.settings.polish_on_stop,
                            )
                            .on_change(cx.listener(|this, on: &bool, _, cx| {
                                let on = *on;
                                this.edit_settings(cx, |s| s.polish_on_stop = on)
                            })),
                        ),
                    ),
            )
            .child(
                section()
                    .child(title("Vozes"))
                    .child(about(
                        "Guarda uma impressão vocal e um trecho de quem fala, só neste computador, para sugerir nomes.",
                    ))
                    .child(
                        div().child(
                            switch(
                                "voices",
                                "Lembrar das vozes",
                                self.settings.remember_voices,
                            )
                            .on_change(cx.listener(|this, on: &bool, _, cx| {
                                let on = *on;
                                this.edit_settings(cx, |s| s.remember_voices = on)
                            })),
                        ),
                    )
                    .child(about(
                        "Ao reconhecer: cauteloso sugere menos e erra menos; ousado reconhece mais, mas pode confundir vozes parecidas. Vale para as próximas gravações.",
                    ))
                    .child(recognition),
            )
            .child(
                section()
                    .child(title("Pasta dos projetos"))
                    .child(about(
                        "Trocar a pasta não move nada: os projetos de antes ficam onde estão e voltam a aparecer se você voltar para ela.",
                    ))
                    .child(div().text_sm().child(self.root.display().to_string()))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                Button::new("folder-choose")
                                    .outline()
                                    .small()
                                    .label("Escolher pasta")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.choose_folder(window, cx)
                                    })),
                            )
                            .when(self.settings.folder.is_some(), |d| {
                                d.child(
                                    Button::new("folder-usual")
                                        .ghost()
                                        .small()
                                        .label("Voltar para Documentos")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.use_folder(None, window, cx)
                                        })),
                                )
                            }),
                    ),
            )
            .child(section().child(title("Tema")).child(appearance))
            .child(
                section()
                    .child(title("Atualizações"))
                    .child(about(
                        "O app procura versões novas no GitHub e as baixa. Só instala quando você clicar.",
                    ))
                    .child(
                        div().child(
                            switch(
                                "check-updates",
                                "Procurar e baixar sozinho",
                                self.settings.check_updates,
                            )
                            .on_change(cx.listener(|this, on: &bool, _, cx| {
                                let on = *on;
                                this.edit_settings(cx, |s| s.check_updates = on)
                            })),
                        ),
                    )
                    .child(self.render_update_status(cx)),
            );
        div()
            .id("settings")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(page)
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
