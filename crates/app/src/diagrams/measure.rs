//! Medição de quadros: anima cada cena por alguns segundos e escreve um resumo.
//!
//! O intervalo entre quadros é limitado pelo monitor. O tempo de pintura é só do processador, e
//! diz quanta folga existe; o da placa de vídeo não aparece aqui.

use super::{Diagrams, Page, View, solid::Solid};
use gpui_kit::*;
use std::{
    cell::Cell,
    fmt::Write as _,
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

const SCENE: Duration = Duration::from_secs(4);
/// O começo de cada cena enche os caches e não representa o uso.
const WARM_UP: Duration = Duration::from_millis(600);

pub struct Measure {
    /// Onde fica o resumo.
    folder: PathBuf,
    scene: usize,
    started: Option<Instant>,
    last: Option<Instant>,
    painted: Rc<Cell<Duration>>,
    intervals: Vec<f32>,
    paints: Vec<f32>,
    report: String,
}

impl Measure {
    pub fn new(folder: PathBuf) -> Self {
        Self {
            folder,
            scene: 0,
            started: None,
            last: None,
            painted: Rc::default(),
            intervals: Vec::new(),
            paints: Vec::new(),
            report: String::new(),
        }
    }

    pub fn painted(&self) -> Rc<Cell<Duration>> {
        self.painted.clone()
    }
}

fn percentile(values: &mut [f32], fraction: f32) -> f32 {
    values.sort_by(f32::total_cmp);
    let index = (values.len().max(1) - 1) as f32 * fraction;
    values.get(index as usize).copied().unwrap_or(0.)
}

impl Diagrams {
    /// Chamado a cada quadro. Sem medição, não faz nada, e a janela só redesenha quando muda.
    pub(super) fn advance_measure(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        const SCENES: [(&str, usize); 8] = [
            ("Unifilar parado, redesenhado", 0),
            ("Unifilar com zoom e arraste", 0),
            ("Comando com zoom e arraste", 0),
            ("Quadro em 3D girando", 0),
            ("Esfera 3D", 1_000),
            ("Esfera 3D", 5_000),
            ("Esfera 3D", 20_000),
            ("Esfera 3D", 50_000),
        ];
        if self.report.is_none() || self.bounds.get().size.width <= px(0.) {
            return;
        }
        let fitted = self.fitted();
        let Some(measure) = &mut self.measure else { return };
        let now = Instant::now();
        let elapsed = measure.started.map(|started| now - started);
        if let (Some(elapsed), Some(last)) = (elapsed, measure.last)
            && elapsed > WARM_UP
        {
            measure.intervals.push((now - last).as_secs_f32() * 1e3);
            measure.paints.push(measure.painted.get().as_secs_f32() * 1e3);
        }
        measure.last = Some(now);
        if elapsed.is_some_and(|elapsed| elapsed > SCENE) {
            let (name, triangles) = SCENES[measure.scene];
            let name = match triangles {
                0 => name.to_owned(),
                _ => format!("{name}, {} triângulos", self.solid.as_ref().map_or(0, |solid| solid.faces())),
            };
            let total: f32 = measure.intervals.iter().sum();
            let count = measure.intervals.len() as f32;
            let _ = writeln!(
                measure.report,
                "{name}: {:.0} FPS; intervalo p50 {:.1} ms, p99 {:.1} ms; pintura no processador p50 {:.2} ms, p99 {:.2} ms",
                1e3 * count / total,
                percentile(&mut measure.intervals, 0.5),
                percentile(&mut measure.intervals, 0.99),
                percentile(&mut measure.paints, 0.5),
                percentile(&mut measure.paints, 0.99),
            );
            measure.intervals.clear();
            measure.paints.clear();
            measure.started = None;
            measure.last = None;
            measure.scene += 1;
            if measure.scene == SCENES.len() {
                let size = self.bounds.get().size;
                let _ = writeln!(measure.report, "Desenho de {:.0} × {:.0} pontos, escala {}", f32::from(size.width), f32::from(size.height), window.scale_factor());
                let _ = std::fs::write(measure.folder.join("medicao.txt"), &measure.report);
                self.measure = None;
                cx.quit();
                return;
            }
        }
        let started = *measure.started.get_or_insert(now);
        let time = (now - started).as_secs_f32();
        let scene = measure.scene;
        let triangles = SCENES[scene].1;
        if triangles > 0 && time == 0. {
            self.solid = Some(Arc::new(Solid::sphere(triangles)));
        }
        self.page = match scene {
            0 | 1 => Page::Sheet(0),
            2 => Page::Sheet(2),
            _ => Page::Solid,
        };
        self.view = (1..=2).contains(&scene).then(|| {
            let zoom = 2.2 + 1.2 * (time * 1.7).sin();
            let sway = 60. * (time * 2.3).sin();
            View { origin: point(fitted.origin.x * zoom - 200. * (zoom - 1.) + sway, fitted.origin.y * zoom - 150. * (zoom - 1.) + sway), scale: fitted.scale * zoom }
        });
        if scene >= 3 {
            self.angles = (-0.5 + 0.6 * (time * 1.3).sin(), 0.35 + 0.2 * time.sin());
        }
        // Na cena do comando, o motor aparece ligado.
        if scene == 2 && time == 0. {
            let tag = self.report.as_ref().and_then(|report| Some(report.starters.first()?.tags.start.clone()));
            if let Some(tag) = tag {
                let _ = self.actuate(&tag, cx);
                let _ = self.actuate(&tag, cx);
            }
        }
        window.request_animation_frame();
    }
}
