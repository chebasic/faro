//! AFK's own artwork, drawn in code. It stands in whenever a game has no
//! images. It also holds the images of the Steam library entry.

use image::{imageops, Rgba, RgbaImage};

type Rgb = [f32; 3];

const fn rgb(hex: u32) -> Rgb {
    [
        ((hex >> 16) & 255) as f32,
        ((hex >> 8) & 255) as f32,
        (hex & 255) as f32,
    ]
}

/// The light of each backdrop: amber, sea, dusk blue, coral, teal, violet.
const LIGHTS: [Rgb; 6] = [
    rgb(0xf2b84b),
    rgb(0x8fc4bd),
    rgb(0x8ea6e0),
    rgb(0xe98a6b),
    rgb(0x4fb3b0),
    rgb(0xa78bd6),
];

/// Stable across runs, so a game keeps its look.
fn seed(id: &str) -> u64 {
    id.bytes().fold(0xcbf29ce484222325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
    })
}

fn light(id: &str) -> Rgb {
    let index = match id {
        "wowf" => 0,
        "niebla" => 1,
        "cumbres" => 2,
        "ambar" => 3,
        "abismo" => 4,
        "aurora" => 5,
        _ => (seed(id) % LIGHTS.len() as u64) as usize,
    };
    LIGHTS[index]
}

fn hash(n: u64) -> f32 {
    let mut x = n.wrapping_mul(0x9e3779b97f4a7c15);
    x ^= x >> 29;
    x = x.wrapping_mul(0xbf58476d1ce4e5b9);
    x ^= x >> 32;
    (x % 10_000) as f32 / 10_000.0
}

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t)
}

/// An abstract night, `width` by `height`: the arch of AFK's door, rising from
/// below the screen and echoed in ever fainter rings.
pub fn backdrop(id: &str, width: u32, height: u32) -> RgbaImage {
    let light = light(id);
    let night = rgb(0x17151f);
    let seed = seed(id);
    let aspect = width as f32 / height as f32;
    let pixel = 1.0 / height as f32;
    // In units of the height. Each game places its arch a little differently.
    let centre = (aspect * (0.70 + hash(seed) * 0.08), 1.08);
    RgbaImage::from_fn(width, height, |px, py| {
        let x = px as f32 / height as f32;
        let y = py as f32 / height as f32;
        let (dx, dy) = (x - centre.0, y - centre.1);
        let d = dx.hypot(dy);
        // Brighter towards the upper left, as if lit from one side.
        let side = 0.65 - 0.35 * (dx + dy) / d.max(pixel);

        let mut c = mix(rgb(0x121018), night, y);
        c = mix(c, light, (-(d / 0.75).powi(2)).exp() * 0.20);
        // The door itself, barely there.
        let inside = ((0.42 - d) / (2.0 * pixel)).clamp(0.0, 1.0);
        c = mix(c, night, inside * 0.55);
        // Hairline rings, each with a short glow outside it.
        for (i, radius) in [0.42, 0.62, 0.86, 1.14, 1.46].into_iter().enumerate() {
            let strength = 0.30 * 0.66_f32.powi(i as i32) * side;
            let off = d - radius;
            let line = (1.0 - off.abs() / (1.6 * pixel)).clamp(0.0, 1.0);
            let glow = if off > 0.0 {
                (-off / 0.035).exp() * 0.35
            } else {
                0.0
            };
            c = mix(c, light, (line + glow) * strength);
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

/// A small, soft copy: what shows through the glass, a little brighter and
/// richer than behind it. Drawn once, so the glass costs nothing to the
/// graphics processor.
pub fn frosted(source: &RgbaImage) -> RgbaImage {
    let small = imageops::resize(source, 320, 200, imageops::FilterType::Triangle);
    let mut soft = imageops::blur(&small, 4.0);
    for pixel in soft.pixels_mut() {
        let [r, g, b, _] = pixel.0.map(f32::from);
        let grey = 0.3 * r + 0.6 * g + 0.1 * b;
        for (channel, value) in pixel.0.iter_mut().zip([r, g, b]) {
            // Dark pictures are lifted and bright ones held back, so that
            // white text reads on the glass over either.
            let gain = 1.35 - 0.8 * grey / 255.0;
            *channel = ((grey + (value - grey) * 1.3) * gain + 8.0) as u8;
        }
    }
    soft
}

/// The images Steam asks for when a program is added to the library, as they
/// are in `brand/`.
pub fn export(folder: &std::path::Path) -> std::io::Result<()> {
    macro_rules! brand {
        ($file:literal) => {
            include_bytes!(concat!("../../../brand/", $file)).as_slice()
        };
    }
    std::fs::create_dir_all(folder)?;
    for (name, image) in [
        ("portada.png", brand!("03-steam/afk-library-vertical.png")),
        ("cabecera.png", brand!("03-steam/afk-library-horizontal.png")),
        ("fondo.png", brand!("03-steam/afk-library-hero.png")),
        ("logo.png", brand!("03-steam/afk-library-logo.png")),
        ("icono.png", brand!("01-icon/afk-icon-256.png")),
    ] {
        std::fs::write(folder.join(name), image)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_game_always_looks_the_same() {
        assert_eq!(backdrop("abc", 64, 40), backdrop("abc", 64, 40));
        assert_ne!(backdrop("abc", 64, 40), backdrop("abd", 64, 40));
    }
}
