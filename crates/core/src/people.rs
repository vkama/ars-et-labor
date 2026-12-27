//! Quantas pessoas há numa gravação, e o tom de voz de cada uma.
//!
//! A impressão vocal vem de uma rede neural: em 20 vozes do MLS, ela confunde pessoas em 0,5% das
//! comparações, contra 11% a 17% de um espectro médio por FFT. O tom, medido por FFT, só desempata
//! aqui, mas indica bem se a voz é de homem ou de mulher, o que ajuda a dar nome às pessoas.

use rustfft::{FftPlanner, num_complex::Complex};

const RATE: usize = crate::speech::RATE as usize;
/// Semelhança média, de −1 a 1, a partir da qual dois grupos de trechos são da mesma pessoa.
const SAME_PERSON: f32 = 0.35;
/// Quanto cada oitava de diferença no tom, além de um quarto, reduz a semelhança.
const TONE_WEIGHT: f32 = 0.3;
/// Trechos mais curtos não criam pessoas; ficam com a voz mais parecida.
const MIN_SECONDS: f32 = 1.0;
/// Quem falou menos que isso ao todo também: costuma ser risada, tosse ou ruído.
const MIN_TOTAL: f32 = 2.0;
/// Acima disso, só os trechos mais longos formam os grupos, para a conta não crescer demais.
const MAX_GROUPED: usize = 1200;

/// Trecho contínuo de uma voz só.
#[derive(Debug, Clone)]
pub struct Segment {
    /// Em segundos.
    pub seconds: f32,
    /// Vetor unitário; `None` se o trecho é curto demais.
    pub voice: Option<Vec<f32>>,
    /// Tom mediano, em Hz; `None` sem vogais suficientes.
    pub tone: Option<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gender {
    Female,
    Male,
}

impl Gender {
    /// Pelo tom, só quando ele é claro. Em 258 frases do FLEURS pt-BR, entre 145 e 175 Hz há dos
    /// dois; fora daí, nenhuma foi classificada errado.
    pub fn from_tone(tone: f32) -> Option<Self> {
        match tone {
            t if t < 145.0 => Some(Gender::Male),
            t if t > 175.0 => Some(Gender::Female),
            _ => None,
        }
    }
}

/// Pessoa de cada trecho, numeradas a partir de zero, sem saber de antemão quantas são.
pub fn group(segments: &[Segment]) -> Vec<usize> {
    let mut chosen: Vec<usize> = (0..segments.len())
        .filter(|&i| segments[i].voice.is_some())
        .collect();
    if chosen.iter().any(|&i| segments[i].seconds >= MIN_SECONDS) {
        chosen.retain(|&i| segments[i].seconds >= MIN_SECONDS);
    }
    chosen.sort_by(|&a, &b| segments[b].seconds.total_cmp(&segments[a].seconds));
    chosen.truncate(MAX_GROUPED);
    if chosen.is_empty() {
        return vec![0; segments.len()];
    }

    let total = |g: &Vec<usize>| g.iter().map(|&i| segments[i].seconds).sum::<f32>();
    let mut groups = merge(segments, &chosen);
    groups.sort_by(|a, b| total(b).total_cmp(&total(a)));
    let people = groups.iter().filter(|g| total(g) >= MIN_TOTAL).count();
    groups.truncate(people.max(1));

    let mut person: Vec<Option<usize>> = vec![None; segments.len()];
    for (number, group) in groups.iter().enumerate() {
        group.iter().for_each(|&i| person[i] = Some(number));
    }
    let mut last = 0;
    for i in 0..segments.len() {
        let nearest = || {
            segments[i].voice.as_ref()?;
            let score = |g: &Vec<usize>| {
                g.iter()
                    .map(|&j| likeness(&segments[i], &segments[j]))
                    .sum::<f32>()
                    / g.len() as f32
            };
            let scores = groups.iter().map(score).enumerate();
            scores.max_by(|a, b| a.1.total_cmp(&b.1)).map(|(n, _)| n)
        };
        last = person[i].or_else(nearest).unwrap_or(last);
        person[i] = Some(last);
    }
    person.into_iter().flatten().collect()
}

/// Junta os dois grupos mais parecidos, pela média entre todos os pares, enquanto fizer sentido.
fn merge(segments: &[Segment], chosen: &[usize]) -> Vec<Vec<usize>> {
    let mut groups: Vec<Vec<usize>> = chosen.iter().map(|&i| vec![i]).collect();
    let mut like: Vec<Vec<f32>> = chosen
        .iter()
        .map(|&i| {
            let row = chosen.iter();
            row.map(|&j| likeness(&segments[i], &segments[j])).collect()
        })
        .collect();
    loop {
        let mut best = (SAME_PERSON, None);
        for (a, row) in like.iter().enumerate() {
            for (b, &score) in row[..a].iter().enumerate() {
                if score >= best.0 {
                    best = (score, Some((a, b)));
                }
            }
        }
        let Some((a, b)) = best.1 else {
            return groups;
        };
        // A média com o novo grupo sai das médias com cada parte, pelo tamanho delas.
        let (na, nb) = (groups[a].len() as f32, groups[b].len() as f32);
        for k in 0..groups.len() {
            let joined = (like[a][k] * na + like[b][k] * nb) / (na + nb);
            like[b][k] = joined;
            like[k][b] = joined;
        }
        like.swap_remove(a);
        for row in &mut like {
            row.swap_remove(a);
        }
        let moved = groups.swap_remove(a);
        groups[b].extend(moved);
    }
}

fn likeness(a: &Segment, b: &Segment) -> f32 {
    let (Some(x), Some(y)) = (&a.voice, &b.voice) else {
        return 0.0;
    };
    let same: f32 = x.iter().zip(y).map(|(x, y)| x * y).sum();
    let octaves = match (a.tone, b.tone) {
        (Some(x), Some(y)) => (x / y).log2().abs(),
        _ => 0.0,
    };
    same - TONE_WEIGHT * (octaves - 0.25).max(0.0)
}

/// Mede o tom da voz pela autocorrelação, calculada com FFT.
pub struct ToneMeter {
    fft: std::sync::Arc<dyn rustfft::Fft<f32>>,
    window: Vec<f32>,
    /// Autocorrelação da própria janela, para não favorecer tons agudos.
    bias: Vec<f32>,
}

const FRAME: usize = 1024;
const HOP: usize = RATE / 50;
/// De 400 a 65 Hz, em amostras por ciclo.
const SHORTEST: usize = RATE / 400;
const LONGEST: usize = RATE / 65;

impl Default for ToneMeter {
    fn default() -> Self {
        let step = std::f32::consts::TAU / (FRAME - 1) as f32;
        let window: Vec<f32> = (0..FRAME)
            .map(|i| 0.5 - 0.5 * (i as f32 * step).cos())
            .collect();
        let mut meter = Self {
            fft: FftPlanner::new().plan_fft_forward(2 * FRAME),
            window: vec![1.0; FRAME],
            bias: vec![1.0; LONGEST + 1],
        };
        meter.bias = meter.autocorrelation(&window);
        meter.window = window;
        meter
    }
}

impl ToneMeter {
    /// Tom de cada quadro com som de vogal.
    pub fn frames(&self, samples: &[f32]) -> Vec<f32> {
        let frames: Vec<Vec<f32>> = samples
            .windows(FRAME)
            .step_by(HOP)
            .map(|frame| {
                let mean = frame.iter().sum::<f32>() / FRAME as f32;
                frame.iter().map(|s| s - mean).collect()
            })
            .collect();
        let power = |frame: &Vec<f32>| frame.iter().map(|s| s * s).sum::<f32>();
        let loud = median_at(frames.iter().map(power).collect(), 0.95).unwrap_or(0.0) * 0.05;
        frames
            .iter()
            .filter(|frame| power(frame) > loud)
            .filter_map(|frame| self.tone(frame))
            .collect()
    }

    fn tone(&self, frame: &[f32]) -> Option<f32> {
        const VOICED: f32 = 0.6;
        let auto = self.autocorrelation(frame);
        let highest = auto[SHORTEST..].iter().copied().fold(0.0, f32::max);
        if highest < VOICED {
            return None;
        }
        // O primeiro pico quase tão alto quanto o maior: os seguintes são múltiplos do ciclo.
        (SHORTEST + 1..LONGEST)
            .find(|&i| auto[i] >= auto[i - 1] && auto[i] > auto[i + 1] && auto[i] > 0.87 * highest)
            .map(|cycle| RATE as f32 / cycle as f32)
    }

    /// Semelhança do quadro com ele mesmo, deslocado de 0 a [`LONGEST`] amostras.
    fn autocorrelation(&self, frame: &[f32]) -> Vec<f32> {
        let mut buffer = vec![Complex::default(); 2 * FRAME];
        for ((slot, sample), weight) in buffer.iter_mut().zip(frame).zip(&self.window) {
            slot.re = sample * weight;
        }
        self.fft.process(&mut buffer);
        for value in &mut buffer {
            *value = Complex::new(value.norm_sqr(), 0.0);
        }
        self.fft.process(&mut buffer);
        let zero = buffer[0].re.max(f32::MIN_POSITIVE);
        let values = buffer.iter().zip(&self.bias);
        values.map(|(v, bias)| v.re / zero / bias).collect()
    }
}

/// Tom típico, se houver quadros suficientes (0,3 s de vogais).
pub fn typical_tone(frames: Vec<f32>) -> Option<f32> {
    (frames.len() >= 15)
        .then(|| median_at(frames, 0.5))
        .flatten()
}

fn median_at(mut values: Vec<f32>, fraction: f32) -> Option<f32> {
    values.sort_by(f32::total_cmp);
    let last = values.len().checked_sub(1)?;
    values
        .get((last as f32 * fraction).round() as usize)
        .copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Som com harmônicos, como uma vogal.
    fn vowel(tone: f32) -> Vec<f32> {
        let wave = |i: usize, h: usize| {
            let phase = std::f32::consts::TAU * tone * (h * i) as f32 / RATE as f32;
            phase.sin() / h as f32
        };
        (0..RATE)
            .map(|i| (1..8).map(|h| wave(i, h)).sum::<f32>() * 0.1)
            .collect()
    }

    #[test]
    fn measures_the_tone_of_a_voice() {
        let meter = ToneMeter::default();
        for (tone, gender) in [
            (110.0, Some(Gender::Male)),
            (160.0, None),
            (220.0, Some(Gender::Female)),
        ] {
            let measured = typical_tone(meter.frames(&vowel(tone))).unwrap();
            assert!((measured / tone - 1.0).abs() < 0.03, "{tone}: {measured}");
            assert_eq!(Gender::from_tone(measured), gender);
        }
        assert_eq!(typical_tone(meter.frames(&vec![0.0; RATE])), None);
        assert_eq!(typical_tone(meter.frames(&[])), None);
    }

    fn segment(seconds: f32, x: f32, y: f32, tone: Option<f32>) -> Segment {
        let norm = x.hypot(y);
        Segment {
            seconds,
            voice: Some(vec![x / norm, y / norm]),
            tone,
        }
    }

    #[test]
    fn counts_people() {
        let silent = Segment {
            seconds: 0.1,
            voice: None,
            tone: None,
        };
        let segments = [
            segment(4.0, 1.0, 0.1, None),
            segment(3.0, 0.1, 1.0, None),
            silent.clone(),
            segment(3.0, 1.0, -0.1, None),
            segment(0.5, 0.2, 1.0, None), // curto: fica com a voz mais parecida
            segment(1.2, -1.0, -1.0, None), // pouco demais para ser outra pessoa
        ];
        let people = group(&segments);
        assert_eq!(people[..5], [0, 1, 1, 0, 1]);
        assert!(people[5] < 2);
        assert_eq!(group(&[silent]), [0]);
        assert!(group(&[]).is_empty());
    }

    #[test]
    fn tone_breaks_ties() {
        let pair = |tone| {
            let a = segment(5.0, 1.0, 0.0, Some(110.0));
            group(&[a, segment(5.0, 0.45, 0.893, Some(tone))])
        };
        assert_eq!(pair(115.0), [0, 0]);
        assert_eq!(pair(230.0), [0, 1]);
    }
}
