//! The rest of Battle.net's games, shown on the shelf with the pictures of
//! Blizzard's own catalogue. Those belong to Blizzard and are never part of
//! AFK: they are downloaded into the user's data folder.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use afk_api::{Artwork, Backend, Command, Game, Snapshot, State};
use image::{imageops, DynamicImage, RgbaImage};

/// Folder of each game, its name, and its product and version in Blizzard's
/// catalogue, in the order of the shelf.
const GAMES: &[(&str, &str, &str, Option<&str>)] = &[
    ("world-of-warcraft", "World of Warcraft", "WoW", Some("retail")),
    ("world-of-warcraft-mists-of-pandaria-classic", "World of Warcraft: Mists of Pandaria Classic", "WoW", Some("wow_classic")),
    ("diablo-iv", "Diablo IV", "Fen", None),
    ("overwatch", "Overwatch", "Pro", None),
    ("hearthstone", "Hearthstone", "WTCG", None),
    ("diablo-immortal", "Diablo Immortal", "ANBS", None),
    ("diablo-ii-resurrected", "Diablo II: Resurrected", "OSI", None),
    ("diablo-iii", "Diablo III", "D3", None),
    ("warcraft-iii-reforged", "Warcraft III: Reforged", "W3", None),
    ("warcraft-ii-remastered", "Warcraft II: Remastered", "W2R", None),
    ("warcraft-i-remastered", "Warcraft I: Remastered", "W1R", None),
    ("starcraft-remastered", "StarCraft: Remastered", "S1", None),
    ("starcraft-ii", "StarCraft II", "S2", None),
    ("heroes-of-the-storm", "Heroes of the Storm", "Hero", None),
    ("warcraft-rumble", "Warcraft Rumble", "GRY", None),
    ("blizzard-arcade-collection", "Blizzard Arcade Collection", "RTRO", None),
    ("warcraft", "Warcraft", "W1", None),
    ("warcraft-ii", "Warcraft II", "W2", None),
    ("diablo", "Diablo", "D1", None),
];

/// The engine's own games, which only take their pictures from
/// here: folder, the engine's id, product and version.
const OWN: &[(&str, &str, &str, &str)] = &[("wow-forever", "wowf", "WoW", "wowf")];

const CARD: (u32, u32) = (360, 480);
/// Sharp on a 1080p television.
const HERO: (u32, u32) = (1920, 1200);
const LOGO: (u32, u32) = (880, 220);

/// Where the catalogue is kept.
pub fn folder() -> Option<PathBuf> {
    // The same data folder as the rest, which kept the old name.
    Some(crate::prefs::data()?.join("faro/catalog"))
}

/// The games that have at least a card in `folder`.
pub fn load(folder: &Path) -> Vec<Game> {
    let file = |id: &str, name: &str| Some(folder.join(id).join(name)).filter(|f| f.is_file());
    GAMES
        .iter()
        .filter_map(|&(id, title, ..)| {
            let tile = file(id, "card.jpg")?;
            Some(Game {
                id: id.into(),
                title: title.into(),
                description: String::new(),
                artwork: Artwork {
                    hero: file(id, "hero.jpg"),
                    tile: Some(tile),
                    logo: file(id, "logo.png"),
                },
                installed_version: None,
                state: State::Unavailable,
                size: 0,
                size_high_res: None,
            })
        })
        .collect()
}

/// An engine with the catalogue after its own games. The engine ignores what it
/// is told about games it does not know.
pub struct Catalogued {
    engine: Arc<dyn Backend>,
    games: Arc<Mutex<Vec<Game>>>,
    folder: Option<PathBuf>,
}

impl Catalogued {
    pub fn new(engine: Arc<dyn Backend>, folder: Option<&Path>) -> Self {
        let games = folder.map_or_else(Vec::new, load);
        Self {
            engine,
            games: Arc::new(Mutex::new(games)),
            folder: folder.map(Path::to_owned),
        }
    }

    /// Gets the pictures in the background when `folder` has never been
    /// filled. The games join the shelf when they are all there; without a
    /// connection it is tried again the next time.
    pub fn fill(&self, folder: PathBuf, fetch: fn(&Path) -> Result<usize, String>) {
        if std::fs::read_to_string(folder.join(MARK)).is_ok_and(|mark| mark == stamp()) {
            return;
        }
        let games = self.games.clone();
        std::thread::spawn(move || match fetch(&folder) {
            Ok(_) => *games.lock().unwrap() = load(&folder),
            Err(error) => eprintln!("afk-ui: no se han podido descargar las imágenes: {error}"),
        });
    }
}

impl Backend for Catalogued {
    fn snapshot(&self) -> Snapshot {
        let mut snapshot = self.engine.snapshot();
        if let Some(folder) = &self.folder {
            for game in &mut snapshot.games {
                dress(game, folder);
            }
        }
        snapshot
            .games
            .extend(self.games.lock().unwrap().iter().cloned());
        snapshot
    }

    fn send(&self, command: Command) {
        self.engine.send(command);
    }
}

/// Gives one of the engine's games the pictures it lacks.
fn dress(game: &mut Game, folder: &Path) {
    let Some((own, ..)) = OWN.iter().find(|own| own.1 == game.id) else {
        return;
    };
    let file = |name: &str| Some(folder.join(own).join(name)).filter(|f| f.is_file());
    game.artwork.hero = game.artwork.hero.take().or_else(|| file("hero.jpg"));
    game.artwork.logo = game.artwork.logo.take().or_else(|| file("logo.png"));
    game.artwork.tile = game.artwork.tile.take().or_else(|| file("card.jpg"));
}

/// Left in the folder after a whole download. It names the games asked for, so
/// that a new one in the list is fetched too.
const MARK: &str = "fetched";

fn stamp() -> String {
    let folders = GAMES.iter().map(|game| game.0);
    folders
        .chain(OWN.iter().map(|own| own.0))
        .map(|folder| format!("{folder}\n"))
        .collect()
}

/// Downloads the pictures from Blizzard and cuts them into `to`. Returns how
/// many games it got.
pub fn fetch(to: &Path) -> Result<usize, String> {
    let originals = to.with_extension("originals");
    let wanted: Vec<afk_engine::Wanted> = GAMES
        .iter()
        .map(|&(folder, _, product, version)| afk_engine::Wanted {
            folder,
            product,
            version,
        })
        .chain(
            OWN.iter()
                .map(|&(folder, _, product, version)| afk_engine::Wanted {
                    folder,
                    product,
                    version: Some(version),
                }),
        )
        .collect();
    afk_engine::fetch_artwork(&Default::default(), "eu", &wanted, &originals).map_err(
        |error| match error {
            afk_engine::Error::Failed(message) => message,
            afk_engine::Error::Paused => "descarga interrumpida".into(),
        },
    )?;
    let found = cut(&originals, to)?;
    std::fs::write(to.join(MARK), stamp()).map_err(|e| format!("{}: {e}", to.display()))?;
    // Only the cut pictures are ever read.
    let _ = std::fs::remove_dir_all(&originals);
    Ok(found)
}

/// Cuts the pictures in `from` (a folder per game with `cover`, `logo` and
/// `hero`) to the sizes the interface draws, into `to`.
fn cut(from: &Path, to: &Path) -> Result<usize, String> {
    for &(id, ..) in OWN {
        cut_backdrop(&from.join(id), &to.join(id))?;
        own_card(&to.join(id))?;
    }
    let mut found = 0;
    for &(id, ..) in GAMES {
        let source = from.join(id);
        let Some(cover) = open(&source, "cover")? else {
            continue;
        };
        let target = to.join(id);
        cut_backdrop(&source, &target)?;
        // Blizzard's covers already carry the logo.
        let card = cover.resize_to_fill(CARD.0, CARD.1, imageops::FilterType::Lanczos3);
        save(&card.to_rgb8().into(), &target.join("card.jpg"))?;
        found += 1;
    }
    match found {
        0 => Err("Blizzard no ha enviado ninguna imagen".into()),
        _ => Ok(found),
    }
}

/// The catalogue has no cover for these: one is made of the brightest corner of
/// the background, with the logo at its foot.
fn own_card(folder: &Path) -> Result<(), String> {
    let (Some(hero), Some(logo)) = (open(folder, "hero")?, open(folder, "logo")?) else {
        return Ok(());
    };
    let height = hero.height() * 3 / 4;
    let mut card = hero
        .crop_imm(0, 0, height * CARD.0 / CARD.1, height)
        .resize_exact(CARD.0, CARD.1, imageops::FilterType::Lanczos3)
        .brighten(18)
        .to_rgba8();
    let logo = fit(&logo.to_rgba8(), (CARD.0 - 48, CARD.1 / 3));
    let x = (CARD.0 - logo.width()) / 2;
    let y = CARD.1 - logo.height() - 24;
    imageops::overlay(&mut card, &logo, i64::from(x), i64::from(y));
    save(
        &DynamicImage::from(card).to_rgb8().into(),
        &folder.join("card.jpg"),
    )
}

/// The logo and the background of one game.
fn cut_backdrop(source: &Path, target: &Path) -> Result<(), String> {
    std::fs::create_dir_all(target).map_err(|e| format!("{}: {e}", target.display()))?;
    if let Some(logo) = open(source, "logo")? {
        let logo = fit(&trim(&logo.to_rgba8()), LOGO);
        save(&logo.into(), &target.join("logo.png"))?;
    }
    if let Some(hero) = open(source, "hero")? {
        let hero = hero.resize_to_fill(HERO.0, HERO.1, imageops::FilterType::Triangle);
        save(&hero.to_rgb8().into(), &target.join("hero.jpg"))?;
    }
    Ok(())
}

/// The picture called `name` in `folder`, whatever its format.
fn open(folder: &Path, name: &str) -> Result<Option<DynamicImage>, String> {
    let Some(file) = ["jpg", "png", "webp"]
        .iter()
        .map(|ext| folder.join(format!("{name}.{ext}")))
        .find(|f| f.is_file())
    else {
        return Ok(None);
    };
    // Checked against their hash when they arrived.
    let mut reader = image::ImageReader::open(&file)
        .and_then(image::ImageReader::with_guessed_format)
        .map_err(|e| format!("{}: {e}", file.display()))?;
    reader.no_limits();
    reader
        .decode()
        .map(Some)
        .map_err(|e| format!("{}: {e}", file.display()))
}

fn save(image: &DynamicImage, file: &Path) -> Result<(), String> {
    image
        .save(file)
        .map_err(|e| format!("{}: {e}", file.display()))
}

/// Without the empty margins around it.
fn trim(image: &RgbaImage) -> RgbaImage {
    let (mut left, mut top, mut right, mut bottom) = (image.width(), image.height(), 0, 0);
    for (x, y, pixel) in image.enumerate_pixels() {
        if pixel[3] > 8 {
            left = left.min(x);
            top = top.min(y);
            right = right.max(x + 1);
            bottom = bottom.max(y + 1);
        }
    }
    if right <= left {
        return image.clone();
    }
    imageops::crop_imm(image, left, top, right - left, bottom - top).to_image()
}

/// As large as fits in the box, keeping its shape.
fn fit(image: &RgbaImage, (width, height): (u32, u32)) -> RgbaImage {
    let scale = (width as f32 / image.width() as f32).min(height as f32 / image.height() as f32);
    let side = |length: u32| ((length as f32 * scale) as u32).max(1);
    imageops::resize(
        image,
        side(image.width()),
        side(image.height()),
        imageops::FilterType::Lanczos3,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    struct Nothing;

    impl Backend for Nothing {
        fn snapshot(&self) -> Snapshot {
            Snapshot { account: afk_api::Account::SignedOut, games: Vec::new(), locations: Vec::new(), }
        }
        fn send(&self, _: Command) {}
    }

    /// Stands in for the download.
    fn one_game(to: &Path) -> Result<usize, String> {
        std::fs::create_dir_all(to.join("diablo")).unwrap();
        std::fs::write(to.join("diablo/card.jpg"), "").unwrap();
        std::fs::write(to.join(MARK), stamp()).unwrap();
        Ok(1)
    }

    #[test]
    fn games_join_the_shelf_once_downloaded() {
        let folder = std::env::temp_dir().join(format!("afk-fill-{}", std::process::id()));
        let backend = Catalogued::new(Arc::new(Nothing), Some(&folder));
        assert!(backend.snapshot().games.is_empty());
        backend.fill(folder.clone(), one_game);
        for _ in 0..500 {
            if !backend.snapshot().games.is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(backend.snapshot().games.len(), 1);
        // A full folder is left alone.
        backend.fill(folder.clone(), |_| panic!("downloaded twice"));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn what_is_cut_is_loaded() {
        let root = std::env::temp_dir().join(format!("afk-catalog-{}", std::process::id()));
        let (from, to) = (root.join("from"), root.join("to"));
        let source = from.join("diablo");
        std::fs::create_dir_all(&source).unwrap();
        RgbaImage::from_pixel(600, 800, Rgba([90, 20, 20, 255]))
            .save(source.join("cover.png"))
            .unwrap();
        let mut logo = RgbaImage::new(600, 800);
        for x in 100..500 {
            for y in 350..450 {
                logo.put_pixel(x, y, Rgba([255, 255, 255, 255]));
            }
        }
        logo.save(source.join("logo.png")).unwrap();

        assert_eq!(cut(&from, &to), Ok(1));
        let games = load(&to);
        assert_eq!(games.len(), 1);
        assert_eq!(games[0].state, State::Unavailable);
        assert!(games[0].artwork.hero.is_none());
        let logo = image::open(games[0].artwork.logo.as_ref().unwrap()).unwrap();
        assert_eq!((logo.width(), logo.height()), (880, 220));
        assert!(cut(&root.join("nothing"), &to).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
}
