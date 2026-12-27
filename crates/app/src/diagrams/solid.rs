//! Experimento de 3D: o quadro montado, projetado aqui e pintado pela GPUI como polígonos.
//! A GPUI não tem profundidade. Aqui a ordem sai certa porque as peças ficam em camadas e a câmera
//! nunca passa para trás delas; em cena livre, faces que se cruzam sairiam erradas.

use ars_diagram::panel::Panel;
use gpui_kit::*;

type V = [f32; 3];

struct Face {
    corners: Vec<V>,
    normal: V,
    color: u32,
    /// Distância da chapa: a camada de trás é sempre pintada antes.
    layer: f32,
}

/// Medidas em milímetros.
#[derive(Default)]
pub struct Solid {
    faces: Vec<Face>,
    size: f32,
}

fn dot(a: V, b: V) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

impl Solid {
    /// Caixa sem a face de trás, que nunca aparece.
    fn block(&mut self, center: V, size: V, color: u32) {
        let half = size.map(|s| s / 2.);
        for axis in 0..3 {
            for side in [-1f32, 1.] {
                let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
                let corners = [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)].map(|(a, b): (f32, f32)| {
                    let mut p = center;
                    p[axis] += side * half[axis];
                    p[u] += a * half[u];
                    p[v] += b * half[v];
                    p
                });
                let mut normal = [0.; 3];
                normal[axis] = side;
                self.faces.push(Face { corners: corners.to_vec(), normal, color, layer: center[2] });
            }
        }
    }

    /// O quadro: chapa, trilho e um módulo de 18 mm por polo, da esquerda para a direita.
    pub fn panel(panel: &Panel) -> Self {
        const POLE: f32 = 18.;
        let poles: Vec<(usize, bool)> = std::iter::once((3, false))
            .chain(panel.circuits.iter().map(|c| (c.phases.value.poles(), c.motor.is_some())))
            .collect();
        let width: f32 = poles.iter().map(|(poles, _)| *poles as f32 * POLE + 4.).sum();
        let mut solid = Self { size: width + 80., ..Self::default() };
        solid.block([0., 0., -4.], [width + 60., 220., 4.], 0xaab4b0);
        solid.block([0., 0., 1.], [width + 30., 35., 6.], 0xd5dcd9);
        let mut x = -width / 2.;
        for (poles, motor) in poles {
            let module = poles as f32 * POLE;
            let middle = x + module / 2.;
            solid.block([middle, 0., 28.], [module, 85., 48.], 0xf1f3f2);
            solid.block([middle, 0., 60.], [module, 45., 16.], 0xe3e7e5);
            solid.block([middle, 6., 73.], [module - 8., 9., 10.], if motor { 0xd9480f } else { 0x0c7a69 });
            x += module + 4.;
        }
        solid
    }

    /// Uma esfera com cerca de `triangles` triângulos, só para medir.
    pub fn sphere(triangles: usize) -> Self {
        let rings = ((triangles as f32 / 4.).sqrt() as usize).max(3);
        let slices = rings * 2;
        let at = |ring: usize, slice: usize| -> V {
            let (a, b) = (std::f32::consts::PI * ring as f32 / rings as f32, std::f32::consts::TAU * slice as f32 / slices as f32);
            [a.sin() * b.cos(), a.cos(), a.sin() * b.sin()]
        };
        let mut solid = Self { size: 2.6, ..Self::default() };
        for ring in 0..rings {
            for slice in 0..slices {
                let (a, b, c, d) = (at(ring, slice), at(ring, slice + 1), at(ring + 1, slice + 1), at(ring + 1, slice));
                for corners in [[a, b, c], [a, c, d]] {
                    let normal = [0, 1, 2].map(|i| (corners[0][i] + corners[1][i] + corners[2][i]) / 3.);
                    solid.faces.push(Face { corners: corners.to_vec(), normal, color: 0x0c7a69, layer: 0. });
                }
            }
        }
        solid
    }

    pub fn faces(&self) -> usize {
        self.faces.len()
    }

    pub fn paint(&self, area: Bounds<Pixels>, (yaw, pitch): (f32, f32), window: &mut Window) {
        let (sy, cy) = yaw.sin_cos();
        let (sp, cp) = pitch.sin_cos();
        let turn = |[x, y, z]: V| -> V {
            let (x, z) = (x * cy + z * sy, z * cy - x * sy);
            [x, y * cp - z * sp, y * sp + z * cp]
        };
        let distance = self.size * 2.2;
        let center = area.center();
        let zoom = f32::from(area.size.width.min(area.size.height)) * 1.9;
        let light = [0.35, 0.6, 0.72];
        let mut visible: Vec<(f32, &Face, Vec<V>)> = self
            .faces
            .iter()
            .filter_map(|face| {
                let corners: Vec<V> = face.corners.iter().map(|p| turn(*p)).collect();
                let count = corners.len() as f32;
                let middle = [0, 1, 2].map(|i| corners.iter().map(|p| p[i]).sum::<f32>() / count);
                let toward = [-middle[0], -middle[1], distance - middle[2]];
                (dot(turn(face.normal), toward) > 0.).then(|| (dot(toward, toward), face, corners))
            })
            .collect();
        visible.sort_by(|a, b| a.1.layer.total_cmp(&b.1.layer).then(b.0.total_cmp(&a.0)));
        for (_, face, corners) in visible {
            let mut path = PathBuilder::fill();
            for (i, [x, y, z]) in corners.into_iter().enumerate() {
                let k = zoom / (distance - z);
                let at = center + point(px(x * k), px(-y * k));
                match i {
                    0 => path.move_to(at),
                    _ => path.line_to(at),
                }
            }
            path.close();
            let shade = 0.45 + 0.55 * dot(turn(face.normal), light).max(0.);
            let base = rgb(face.color);
            let color = Rgba { r: base.r * shade, g: base.g * shade, b: base.b * shade, a: 1. };
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
        }
    }
}
