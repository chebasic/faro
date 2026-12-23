//! Faro's own artwork, drawn in code. It stands in whenever a game has no
//! images, and fills the Steam library entry.

use image::{imageops, Rgba, RgbaImage};

type Rgb = [f32; 3];

struct Palette {
    zenith: Rgb,
    horizon: Rgb,
    glow: Rgb,
    far: Rgb,
    near: Rgb,
}

const fn rgb(hex: u32) -> Rgb {
    [
        ((hex >> 16) & 255) as f32,
        ((hex >> 8) & 255) as f32,
        (hex & 255) as f32,
    ]
}

const fn palette(zenith: u32, horizon: u32, glow: u32, far: u32, near: u32) -> Palette {
    Palette {
        zenith: rgb(zenith),
        horizon: rgb(horizon),
        glow: rgb(glow),
        far: rgb(far),
        near: rgb(near),
    }
}

/// Dusk, sea fog, peaks, amber valley, deep water, northern lights.
const PALETTES: [Palette; 6] = [
    palette(0x0d1b3e, 0xd9825b, 0xffd9a0, 0x6b4a6e, 0x140f24),
    palette(0x123640, 0x9fc4bd, 0xeef7ea, 0x3f7275, 0x081c22),
    palette(0x1a2350, 0x8ea6e0, 0xf4f0ff, 0x46568f, 0x0c1029),
    palette(0x3a1a1c, 0xe9a23b, 0xfff0b8, 0x9a4a2c, 0x1f0c0c),
    palette(0x04101f, 0x1d6f8f, 0x8ff0e0, 0x0f3d57, 0x020912),
    palette(0x0b0b22, 0x2e7d67, 0xb8ffc9, 0x1d3b4f, 0x07070f),
];

/// Stable across runs, so a game keeps its look.
fn seed(id: &str) -> u64 {
    id.bytes().fold(0xcbf29ce484222325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
    })
}

fn palette_index(id: &str) -> usize {
    match id {
        "wowf" => 0,
        "niebla" => 1,
        "cumbres" => 2,
        "ambar" => 3,
        "abismo" => 4,
        "aurora" => 5,
        _ => (seed(id) % PALETTES.len() as u64) as usize,
    }
}

fn hash(n: u64) -> f32 {
    let mut x = n.wrapping_mul(0x9e3779b97f4a7c15);
    x ^= x >> 29;
    x = x.wrapping_mul(0xbf58476d1ce4e5b9);
    x ^= x >> 32;
    (x % 10_000) as f32 / 10_000.0
}

fn noise(x: f32, seed: u64) -> f32 {
    let i = x.floor();
    let t = x - i;
    let t = t * t * (3.0 - 2.0 * t);
    let a = hash(seed.wrapping_add(i as u64));
    let b = hash(seed.wrapping_add(i as u64 + 1));
    a + (b - a) * t
}

fn ridge(x: f32, seed: u64) -> f32 {
    noise(x * 3.0, seed) * 0.6
        + noise(x * 8.0, seed ^ 77) * 0.28
        + noise(x * 23.0, seed ^ 99) * 0.12
}

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t)
}

/// A landscape with a lighthouse, `width` by `height`.
pub fn landscape(id: &str, width: u32, height: u32) -> RgbaImage {
    let p = &PALETTES[palette_index(id)];
    let seed = seed(id);
    let aspect = width as f32 / height as f32;
    let soft = 1.5 / height as f32;
    // In units of the height.
    let sun = (aspect * 0.70, 0.40);
    let tower = (aspect * 0.79, 0.34);
    RgbaImage::from_fn(width, height, |px, py| {
        let x = px as f32 / height as f32;
        let y = py as f32 / height as f32;
        let mut c = mix(p.zenith, p.horizon, (y / 0.68).powf(1.7));

        let d = ((x - sun.0).powi(2) + (y - sun.1).powi(2)).sqrt();
        c = mix(c, p.glow, (-d * 4.2).exp() * 0.85);
        c = mix(c, p.glow, (0.085 - d) / soft);

        // Stars in the upper sky, one per cell at most.
        let cell = (u64::from(px / 14), u64::from(py / 14));
        let n = seed ^ (cell.0 << 20) ^ cell.1;
        if y < 0.42 && hash(n) > 0.93 {
            let at = (hash(n ^ 1) * 14.0, hash(n ^ 2) * 14.0);
            let d = ((px % 14) as f32 - at.0).hypot((py % 14) as f32 - at.1);
            c = mix(c, p.glow, (1.3 - d) * (0.42 - y) * 2.6);
        }

        // Three ranges, each nearer one darker.
        for (i, (base, amp)) in [(0.66, 0.24), (0.76, 0.20), (0.90, 0.20)]
            .iter()
            .enumerate()
        {
            let top = base - ridge(x + i as f32 * 3.7, seed.wrapping_add(i as u64 * 1009)) * amp;
            let colour = mix(p.far, p.near, i as f32 / 2.0);
            // Haze settles at the foot of each range.
            let colour = mix(
                colour,
                p.horizon,
                (y - top - 0.03) * 1.4 * (1.0 - i as f32 / 2.0),
            );
            c = mix(c, colour, (y - top) / soft);

            // The lighthouse stands behind the nearest range.
            if i == 1 {
                c = lighthouse(c, p, (x - tower.0, y - tower.1), soft);
            }
        }

        // Fine grain hides banding in the gradients.
        let grain = (hash(seed ^ (u64::from(px) << 24) ^ u64::from(py)) - 0.5) * 3.0;
        Rgba([
            (c[0] + grain) as u8,
            (c[1] + grain) as u8,
            (c[2] + grain) as u8,
            255,
        ])
    })
}

/// `at` is relative to the lamp.
fn lighthouse(c: Rgb, p: &Palette, at: (f32, f32), soft: f32) -> Rgb {
    let (dx, dy) = at;
    let mut c = c;
    // Two beams, widening away from the lamp.
    let reach = dx.abs();
    let half = 0.008 + reach * 0.12;
    let beam = (1.0 - (dy + dx * 0.10).abs() / half).max(0.0);
    c = mix(c, p.glow, beam * (-reach * 1.6).exp() * 0.55);
    let inside = |w: f32, top: f32, bottom: f32| {
        ((w - dx.abs()) / soft).clamp(0.0, 1.0)
            * ((dy - top) / soft).clamp(0.0, 1.0)
            * ((bottom - dy) / soft).clamp(0.0, 1.0)
    };
    let shade = mix(p.near, p.far, 0.25);
    // Roof, gallery and tapering tower.
    c = mix(c, shade, inside((dy + 0.062) * 0.9, -0.060, -0.024));
    c = mix(c, shade, inside(0.034, 0.018, 0.032));
    c = mix(c, shade, inside(0.018 + (dy - 0.03) * 0.07, 0.030, 0.50));
    c = mix(c, p.glow, inside(0.018, -0.024, 0.018));
    let d = dx.hypot(dy);
    mix(c, p.glow, (-d * 38.0).exp() * 0.9)
}

/// A small, very soft copy: what shows through frosted glass. Drawn once, so
/// the glass costs nothing to the graphics processor.
pub fn frosted(source: &RgbaImage) -> RgbaImage {
    let small = imageops::resize(source, 160, 100, imageops::FilterType::Triangle);
    imageops::blur(&small, 5.0)
}

/// The word FARO as thick strokes, on a transparent background.
pub fn wordmark(height: u32) -> RgbaImage {
    // Each letter in a box 0.7 wide by 1 tall, as line segments.
    type Segment = (f32, f32, f32, f32);
    const F: &[Segment] = &[(0., 0., 0., 1.), (0., 0., 0.62, 0.), (0., 0.48, 0.5, 0.48)];
    const A: &[Segment] = &[
        (0., 1., 0.35, 0.),
        (0.35, 0., 0.7, 1.),
        (0.14, 0.64, 0.56, 0.64),
    ];
    const R: &[Segment] = &[
        (0., 0., 0., 1.),
        (0., 0., 0.42, 0.),
        (0.42, 0., 0.62, 0.14),
        (0.62, 0.14, 0.62, 0.36),
        (0.62, 0.36, 0.42, 0.50),
        (0.42, 0.50, 0., 0.50),
        (0.34, 0.50, 0.66, 1.),
    ];
    const O: &[Segment] = &[
        (0.2, 0., 0.5, 0.),
        (0.5, 0., 0.7, 0.24),
        (0.7, 0.24, 0.7, 0.76),
        (0.7, 0.76, 0.5, 1.),
        (0.5, 1., 0.2, 1.),
        (0.2, 1., 0., 0.76),
        (0., 0.76, 0., 0.24),
        (0., 0.24, 0.2, 0.),
    ];
    let stroke = 0.075;
    let advance = 0.98;
    let scale = height as f32 / (1.0 + 2.0 * stroke);
    let width = ((3.0 * advance + 0.7 + 2.0 * stroke) * scale) as u32;
    let segments: Vec<Segment> = [F, A, R, O]
        .iter()
        .enumerate()
        .flat_map(|(i, letter)| {
            let x = i as f32 * advance;
            letter.iter().map(move |s| (s.0 + x, s.1, s.2 + x, s.3))
        })
        .collect();
    RgbaImage::from_fn(width, height, |px, py| {
        let x = px as f32 / scale - stroke;
        let y = py as f32 / scale - stroke;
        let d = segments
            .iter()
            .map(|&(ax, ay, bx, by)| {
                let (vx, vy) = (bx - ax, by - ay);
                let t = (((x - ax) * vx + (y - ay) * vy) / (vx * vx + vy * vy)).clamp(0.0, 1.0);
                (x - ax - vx * t).hypot(y - ay - vy * t)
            })
            .fold(f32::MAX, f32::min);
        let alpha = ((stroke - d) * scale + 0.5).clamp(0.0, 1.0);
        Rgba([255, 255, 255, (alpha * 255.0) as u8])
    })
}

/// The landscape with the wordmark over it, for Steam's covers and icon.
fn cover(width: u32, height: u32, word: f32) -> RgbaImage {
    let mut base = landscape("wowf", width, height);
    let mark = wordmark(((width as f32 * word) / 4.0).max(8.0) as u32);
    let x = (width.saturating_sub(mark.width())) / 2;
    let y = height / 9;
    imageops::overlay(&mut base, &mark, i64::from(x), i64::from(y));
    base
}

/// The images Steam asks for when a program is added to the library.
pub fn export(folder: &std::path::Path) -> Result<(), image::ImageError> {
    std::fs::create_dir_all(folder)?;
    let save = |name: &str, image: RgbaImage| image.save(folder.join(name));
    save("portada.png", cover(600, 900, 0.80))?;
    save("cabecera.png", cover(920, 430, 0.42))?;
    save("fondo.png", landscape("wowf", 1920, 620))?;
    save("logo.png", wordmark(240))?;
    save("icono.png", cover(256, 256, 0.82))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_game_always_looks_the_same() {
        assert_eq!(landscape("abc", 64, 40), landscape("abc", 64, 40));
        assert_ne!(landscape("abc", 64, 40), landscape("abd", 64, 40));
    }

    #[test]
    fn the_wordmark_is_transparent_around_the_letters() {
        let w = wordmark(100);
        assert_eq!(w.get_pixel(w.width() - 1, 0)[3], 0);
        assert!(w.pixels().any(|p| p[3] == 255));
    }
}
