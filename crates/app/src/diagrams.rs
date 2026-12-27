//! Diagramas elétricos na tela: abrir a planilha, navegar pelas folhas, ver de onde veio cada
//! valor e acionar o circuito para ver o que energiza.

mod measure;
mod paint;
mod solid;

use ars_diagram::{
    calc::Verdict,
    dxf,
    export,
    netlist::{Connection, State},
    report::{Report, Subject},
    sheet::{HEIGHT, P, Sheet, WIDTH},
    units::Quantity as _,
};
use gpui_kit::{
    component::{
        ActiveTheme as _, Selectable as _, Sizable as _,
        button::{Button, ButtonVariants as _},
    },
    prelude::FluentBuilder as _,
    *,
};
use solid::Solid;
use std::{cell::Cell, collections::{BTreeMap, BTreeSet}, path::PathBuf, rc::Rc, sync::Arc, time::Duration};

pub use measure::Measure;

/// Quanto a roda do mouse aproxima, por pixel rolado.
const ZOOM_SPEED: f32 = 0.0025;
/// Pixels que o mouse anda antes de um clique virar arraste.
const DRAG: f32 = 4.;

/// Que parte da folha aparece. `scale` é pixels por milímetro.
#[derive(Clone, Copy, Debug)]
pub struct View {
    pub origin: Point<f32>,
    pub scale: f32,
}

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Sheet(usize),
    Solid,
}

enum Format {
    Pdf,
    Dxf,
}

struct Press {
    from: Point<Pixels>,
    view: View,
    angles: (f32, f32),
    dragging: bool,
    /// Botoeira segurada; solta junto com o mouse.
    button: Option<String>,
}

pub struct Diagrams {
    report: Option<Report>,
    sources: Vec<PathBuf>,
    /// Folhas como estão agora, com os contatos na posição simulada.
    sheets: Vec<Arc<Sheet>>,
    problems: Vec<String>,
    notice: Option<String>,
    page: Page,
    /// `None` ajusta a folha à janela.
    view: Option<View>,
    /// Onde o desenho apareceu no último quadro.
    bounds: Rc<Cell<Bounds<Pixels>>>,
    press: Option<Press>,
    selected: Option<String>,
    /// O que a pessoa atuou e o que resultou, em cada circuito.
    held: Vec<(Subject, BTreeSet<String>, State)>,
    /// Relés de tempo contando, por partida. Tirar daqui cancela.
    timers: BTreeMap<usize, Task<()>>,
    solid: Option<Arc<Solid>>,
    angles: (f32, f32),
    measure: Option<Measure>,
}

pub fn load_font(cx: &App) {
    // Sem a fonte, o texto sai na do sistema; a geometria continua certa.
    let _ = cx.text_system().add_fonts(vec![ars_diagram::sheet::FONT.into()]);
}

fn today() -> String {
    ars_core::today()
}

impl Diagrams {
    pub fn new(sources: Vec<PathBuf>, measure: Option<Measure>, cx: &mut Context<Self>) -> Self {
        load_font(cx);
        let mut this = Self {
            report: None,
            sources: Vec::new(),
            sheets: Vec::new(),
            problems: Vec::new(),
            notice: None,
            page: Page::Sheet(0),
            view: None,
            bounds: Rc::default(),
            press: None,
            selected: None,
            held: Vec::new(),
            timers: BTreeMap::new(),
            solid: None,
            angles: (-0.5, 0.35),
            measure,
        };
        if !sources.is_empty() {
            this.open(sources, cx);
        }
        this
    }

    fn open(&mut self, sources: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.notice = None;
        self.problems.clear();
        match Report::read(&sources, &today()) {
            Ok(report) => {
                let starters = report.starters.iter().enumerate();
                let ready = starters.map(|(i, starter)| (Subject::Starter(i), starter.ready()));
                let tags = report.single_line.components.iter().map(|component| component.tag.clone());
                let breakers = tags.filter(|tag| tag.starts_with('Q')).collect();
                self.held = std::iter::once((Subject::SingleLine, breakers))
                    .chain(ready)
                    .map(|(subject, held)| (subject, held, State::default()))
                    .collect();
                self.solid = Some(Arc::new(Solid::panel(&report.panel)));
                self.page = Page::Sheet(0);
                self.view = None;
                self.selected = None;
                self.report = Some(report);
                self.sources = sources;
                self.timers.clear();
                self.simulate(cx);
            }
            Err(error) => self.problems = format!("{error:#}").lines().map(str::to_owned).collect(),
        }
        cx.notify();
    }

    fn choose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Abrir".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = chosen.await {
                let _ = this.update(cx, |this, cx| this.open(paths, cx));
            }
        })
        .detach();
    }

    fn export(&mut self, format: Format, window: &mut Window, cx: &mut Context<Self>) {
        let Some(report) = &self.report else { return };
        // O arquivo sai com tudo em repouso, seja qual for a simulação na tela.
        let file = match format {
            Format::Pdf => export::pdf(&report.sheets, &report.panel.project.value),
            Format::Dxf => Ok(dxf::dxf(&report.sheets).into_bytes()),
        };
        let (kind, extension) = match format {
            Format::Pdf => ("PDF", "pdf"),
            Format::Dxf => ("DXF", "dxf"),
        };
        let folder = self.sources.first().and_then(|source| source.parent());
        let name = format!("{}.{extension}", report.panel.name.value.replace(['/', '\\', ':'], "-"));
        let target = cx.prompt_for_new_path(folder.unwrap_or(&PathBuf::new()), Some(&name));
        cx.spawn_in(window, async move |this, cx| {
            let result = async {
                let Some(path) = target.await?? else {
                    return anyhow::Ok(None);
                };
                let path = path.with_extension(extension);
                std::fs::write(&path, file?)?;
                Ok(Some(path))
            };
            let notice = match result.await {
                Ok(None) => return,
                Ok(Some(path)) => format!("{kind} salvo em {}", path.display()),
                Err(error) => format!("Não consegui salvar o {kind}: {error:#}"),
            };
            let _ = this.update(cx, |this, cx| {
                this.notice = Some(notice);
                cx.notify();
            });
        })
        .detach();
    }

    // --- Simulação --------------------------------------------------------------------------

    fn subject(&self) -> Subject {
        match (self.page, &self.report) {
            (Page::Sheet(page), Some(report)) => report.subject(page),
            _ => Subject::Text,
        }
    }

    /// Recalcula todos os circuitos e redesenha as folhas com os contatos no lugar.
    fn simulate(&mut self, cx: &mut Context<Self>) {
        let Some(report) = &self.report else { return };
        for (subject, held, state) in &mut self.held {
            if let Some(list) = report.netlist(*subject) {
                *state = list.settle(held, state);
            }
        }
        for (i, starter) in report.starters.iter().enumerate() {
            let Some(star_delta) = &starter.star_delta else { continue };
            let Some((_, held, state)) = self.held.iter_mut().find(|(other, ..)| *other == Subject::Starter(i)) else { continue };
            if !state.is_on(&star_delta.timer) {
                held.remove(&star_delta.elapsed);
                self.timers.remove(&i);
            } else if !held.contains(&star_delta.elapsed) {
                let (time, elapsed) = (Duration::from_secs_f64(star_delta.time.0), star_delta.elapsed.clone());
                self.timers.entry(i).or_insert_with(|| {
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(time).await;
                        let _ = this.update(cx, |this, cx| {
                            if let Some((_, held, _)) = this.held.iter_mut().find(|(other, ..)| *other == Subject::Starter(i)) {
                                held.insert(elapsed);
                            }
                            this.simulate(cx);
                            cx.notify();
                        });
                    })
                });
            }
        }
        let held = &self.held;
        let live = |subject: Subject| held.iter().find(|(other, ..)| *other == subject).map(|(_, _, state)| state);
        self.sheets = report.draw(&live, &today()).into_iter().map(Arc::new).collect();
    }

    fn state(&self) -> Option<&State> {
        let subject = self.subject();
        self.held.iter().find(|(other, ..)| *other == subject).map(|(_, _, state)| state)
    }

    /// Botoeiras só enquanto o mouse segura; disjuntores e o relé térmico trocam a cada clique.
    fn actuate(&mut self, tag: &str, cx: &mut Context<Self>) -> Option<String> {
        let subject = self.subject();
        let report = self.report.as_ref()?;
        let list = report.netlist(subject)?;
        let relays = |tag: &str| {
            list.elements.iter().any(|e| matches!(e, ars_diagram::netlist::Element::Load { tag: other, .. } if other == tag))
        };
        let moves = |tag: &str| {
            list.elements.iter().any(|e| matches!(e, ars_diagram::netlist::Element::Contact { by, .. } if by == tag))
        };
        if !moves(tag) || relays(tag) {
            return None;
        }
        let momentary = match subject {
            Subject::Starter(i) => {
                let tags = &report.starters[i].tags;
                tag == tags.start || tag == tags.stop
            }
            _ => false,
        };
        let (_, held, _) = self.held.iter_mut().find(|(other, ..)| *other == subject)?;
        if !held.remove(tag) {
            held.insert(tag.to_owned());
        }
        self.simulate(cx);
        momentary.then(|| tag.to_owned())
    }

    // --- Mouse ------------------------------------------------------------------------------

    fn fitted(&self) -> View {
        let size = self.bounds.get().size;
        let (width, height) = (f32::from(size.width), f32::from(size.height));
        let scale = (width / WIDTH).min(height / HEIGHT) * 0.97;
        View {
            origin: point((width - WIDTH * scale) / 2., (height - HEIGHT * scale) / 2.),
            scale,
        }
    }

    fn on_sheet(&self, at: Point<Pixels>) -> P {
        let view = self.view.unwrap_or_else(|| self.fitted());
        let at = at - self.bounds.get().origin;
        P((f32::from(at.x) - view.origin.x) / view.scale, (f32::from(at.y) - view.origin.y) / view.scale)
    }

    fn zoom(&mut self, at: Point<Pixels>, factor: f32) {
        let fitted = self.fitted();
        let view = self.view.unwrap_or(fitted);
        let scale = (view.scale * factor).clamp(fitted.scale * 0.5, fitted.scale * 40.);
        let at = at - self.bounds.get().origin;
        let keep = |at: Pixels, origin: f32| f32::from(at) - (f32::from(at) - origin) * scale / view.scale;
        self.view = Some(View { origin: point(keep(at.x, view.origin.x), keep(at.y, view.origin.y)), scale });
    }

    fn on_scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let delta = f32::from(event.delta.pixel_delta(px(40.)).y);
        if self.page != Page::Solid {
            self.zoom(event.position, (delta * ZOOM_SPEED).exp());
            cx.notify();
        }
    }

    fn on_press(&mut self, event: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let mut button = None;
        if let Page::Sheet(page) = self.page
            && let Some(sheet) = self.sheets.get(page).cloned()
        {
            self.selected = sheet.component_at(self.on_sheet(event.position)).map(str::to_owned);
            if let Some(tag) = self.selected.clone() {
                button = self.actuate(&tag, cx);
            }
        }
        self.press = Some(Press {
            from: event.position,
            view: self.view.unwrap_or_else(|| self.fitted()),
            angles: self.angles,
            dragging: false,
            button,
        });
        cx.notify();
    }

    fn on_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(press) = &mut self.press else { return };
        if event.pressed_button != Some(MouseButton::Left) {
            return self.release(cx);
        }
        let moved = event.position - press.from;
        let (dx, dy) = (f32::from(moved.x), f32::from(moved.y));
        press.dragging |= dx.hypot(dy) > DRAG;
        if !press.dragging || press.button.is_some() {
            return;
        }
        match self.page {
            Page::Solid => {
                self.angles = ((press.angles.0 + dx * 0.008).clamp(-1.1, 1.1), (press.angles.1 + dy * 0.008).clamp(-1.4, 1.4));
            }
            Page::Sheet(_) => {
                let origin = point(press.view.origin.x + dx, press.view.origin.y + dy);
                self.view = Some(View { origin, ..press.view });
            }
        }
        cx.notify();
    }

    fn release(&mut self, cx: &mut Context<Self>) {
        if let Some(tag) = self.press.take().and_then(|press| press.button) {
            let subject = self.subject();
            if let Some((_, held, _)) = self.held.iter_mut().find(|(other, ..)| *other == subject) {
                held.remove(&tag);
            }
            self.simulate(cx);
        }
        cx.notify();
    }

    fn show(&mut self, page: Page, cx: &mut Context<Self>) {
        self.release(cx);
        self.page = page;
        self.view = None;
        self.selected = None;
    }

    // --- Tela -------------------------------------------------------------------------------

    fn render_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let tabs = self.sheets.iter().enumerate().map(|(i, sheet)| {
            Button::new(("sheet", i))
                .ghost()
                .small()
                .label(sheet.title.clone())
                .selected(self.page == Page::Sheet(i))
                .on_click(cx.listener(move |this, _, _, cx| this.show(Page::Sheet(i), cx)))
        });
        let tabs: Vec<_> = tabs.collect();
        let ready = self.report.is_some();
        div()
            .flex_none()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .px_3()
            .py_2()
            .children(tabs)
            .when(ready, |bar| {
                bar.child(
                    Button::new("solid")
                        .ghost()
                        .small()
                        .label("3D (teste)")
                        .selected(self.page == Page::Solid)
                        .on_click(cx.listener(|this, _, _, cx| this.show(Page::Solid, cx))),
                )
            })
            .child(div().flex_1())
            .when(ready, |bar| {
                bar.child(Button::new("fit").ghost().small().label("Ajustar").tooltip("Mostrar a folha inteira").on_click(cx.listener(|this, _, _, cx| {
                    this.view = None;
                    cx.notify();
                })))
                .child(Button::new("open").ghost().small().label("Abrir planilha").on_click(cx.listener(|this, _, window, cx| this.choose(window, cx))))
                .child(Button::new("dxf").ghost().small().label("Salvar DXF").tooltip("Para abrir no AutoCAD").on_click(cx.listener(|this, _, window, cx| this.export(Format::Dxf, window, cx))))
                .child(Button::new("export").primary().small().label("Salvar PDF").on_click(cx.listener(|this, _, window, cx| this.export(Format::Pdf, window, cx))))
            })
    }

    fn render_details(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let report = self.report.as_ref();
        let list = report.and_then(|report| report.netlist(self.subject()));
        let component = self.selected.as_ref().and_then(|tag| list?.component(tag));
        let status = match (self.subject(), self.state(), report) {
            (Subject::Starter(i), Some(state), Some(report)) => {
                let motor = &report.starters[i].tags.motor;
                Some(match state.motors.get(motor).map(|run| run.connection) {
                    None => format!("{motor} parado"),
                    Some(Connection::Direct) => format!("{motor} ligado"),
                    Some(Connection::Star) => format!("{motor} em estrela"),
                    Some(Connection::Delta) => format!("{motor} em triângulo"),
                    Some(Connection::Faulty) => format!("{motor} com ligação errada"),
                })
            }
            _ => None,
        };
        let hint: SharedString = match (self.page, self.subject()) {
            (Page::Solid, _) => "Arraste para girar. As larguras seguem os polos de cada disjuntor (18 mm por polo); o resto da caixa é ilustrativo.".into(),
            (_, Subject::Starter(i)) => {
                let starter = report.and_then(|report| report.starters.get(i));
                starter.map_or(String::new(), |starter| {
                    let (start, stop) = (&starter.tags.start, &starter.tags.stop);
                    let change = starter.star_delta.as_ref().map_or(String::new(), |star_delta| {
                        format!(" A passagem para triângulo leva {}, o ajuste de {}.", star_delta.time.show(), star_delta.timer)
                    });
                    format!("Segure {start} para ligar e {stop} para desligar.{change} Clique no relé térmico ou num disjuntor para atuá-lo.")
                }).into()
            }
            (_, Subject::SingleLine) => "Clique num disjuntor para abrir ou fechar, ou em qualquer componente para ver os dados.".into(),
            _ => "Use a roda do mouse para aproximar e arraste para mover.".into(),
        };
        let pending: Vec<_> = report
            .into_iter()
            .flat_map(Report::pending)
            .map(|check| {
                let color = if check.verdict == Verdict::Fail { theme.danger } else { theme.muted_foreground };
                div().text_xs().text_color(color).child(format!("{}: {}", check.subject, check.text))
            })
            .collect();
        div()
            .id("details")
            .flex_none()
            .w(px(250.))
            .h_full()
            .overflow_y_scroll()
            .border_l_1()
            .border_color(theme.border)
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
            .children(status.map(|status| div().text_lg().child(status)))
            .child(div().text_xs().text_color(theme.muted_foreground).child(hint))
            .children(component.map(|component| {
                let facts = component.facts.iter().map(|fact| {
                    div()
                        .flex()
                        .flex_col()
                        .child(div().flex().justify_between().gap_2().text_sm().child(fact.name.clone()).child(fact.value.clone()))
                        .child(div().text_xs().text_color(theme.muted_foreground).child(fact.origin.clone()))
                });
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().text_lg().child(component.tag.clone()))
                    .child(div().text_sm().text_color(theme.muted_foreground).child(component.name.clone()))
                    .children(facts.collect::<Vec<_>>())
            }))
            .when(!pending.is_empty(), |d| d.child(div().text_sm().child("Falta conferir")).children(pending))
    }

    fn render_drawing(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let bounds = self.bounds.clone();
        let view = self.view;
        let fitted = self.fitted();
        let colors = paint::Colors::paper();
        let measured = self.measure.as_ref().map(Measure::painted);
        let content = match self.page {
            Page::Solid => self.solid.clone().map(|solid| paint::Content::Solid(solid, self.angles)),
            Page::Sheet(page) => self.sheets.get(page).map(|sheet| paint::Content::Sheet {
                sheet: sheet.clone(),
                state: self.state().cloned(),
                selected: self.selected.clone(),
            }),
        };
        let entity = cx.entity().downgrade();
        canvas(
            move |area, window, cx| {
                // O ajuste depende do tamanho, que só se sabe agora.
                if bounds.replace(area) != area {
                    window.defer(cx, move |_, cx| {
                        let _ = entity.update(cx, |_, cx| cx.notify());
                    });
                }
            },
            move |area, _, window, cx| {
                let start = std::time::Instant::now();
                window.with_content_mask(Some(ContentMask { bounds: area }), |window| {
                    if let Some(content) = &content {
                        content.paint(area, view.unwrap_or(fitted), &colors, window, cx);
                    }
                });
                if let Some(measured) = measured {
                    measured.set(start.elapsed());
                }
            },
        )
        .size_full()
    }
}

impl Render for Diagrams {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.advance_measure(window, cx);
        let theme = cx.theme().clone();
        let empty = self.report.is_none();
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.background)
            .text_color(theme.foreground)
            .drag_over::<ExternalPaths>(|style, _, _, cx| style.bg(cx.theme().accent))
            .on_drop(cx.listener(|this, dropped: &ExternalPaths, _, cx| {
                // A janela principal trataria os arquivos como áudio.
                cx.stop_propagation();
                this.open(dropped.paths().to_vec(), cx);
            }))
            .child(self.render_bar(cx))
            .children(self.notice.clone().map(|notice| div().px_4().pb_2().text_sm().child(notice)))
            .children((!self.problems.is_empty()).then(|| {
                let problems = self.problems.iter().map(|problem| div().text_sm().child(problem.clone()));
                div()
                    .px_4()
                    .pb_3()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().text_color(theme.danger).child("Corrija a planilha e abra de novo"))
                    .children(problems.collect::<Vec<_>>())
            }))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .when(empty, |d| {
                        d.items_center().justify_center().child(
                            div()
                                .flex()
                                .flex_col()
                                .items_center()
                                .gap_3()
                                .child(div().text_color(theme.muted_foreground).child("Abra as planilhas do quadro, em Excel ou CSV"))
                                .child(Button::new("first").primary().label("Abrir planilha").on_click(cx.listener(|this, _, window, cx| this.choose(window, cx)))),
                        )
                    })
                    .when(!empty, |d| {
                        d.child(
                            div()
                                .id("drawing")
                                .bg(rgb(0xf4f6f5))
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .on_scroll(cx.listener(Self::on_scroll))
                                .on_mouse_down(MouseButton::Left, cx.listener(Self::on_press))
                                .on_mouse_move(cx.listener(Self::on_move))
                                .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| this.release(cx)))
                                .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, _, cx| this.release(cx)))
                                .child(self.render_drawing(cx)),
                        )
                        .child(self.render_details(cx))
                    }),
            )
    }
}
