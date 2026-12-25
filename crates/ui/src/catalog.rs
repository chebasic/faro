//! The rest of Battle.net's games, shown in the catalogue with the pictures of
//! Blizzard's own. Those belong to Blizzard and are never part of
//! AFK: they are downloaded into the user's data folder.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use afk_api::{Artwork, Backend, Command, Game, Snapshot, State};
use image::{imageops, DynamicImage, RgbaImage};

/// Folder of each game, its name, and its product and version in Blizzard's
/// catalogue, in the order to show them.
const GAMES: &[(&str, &str, &str, Option<&str>)] = &[
    (
        "world-of-warcraft",
        "World of Warcraft",
        "WoW",
        Some("retail"),
    ),
    (
        "world-of-warcraft-mists-of-pandaria-classic",
        "World of Warcraft: Mists of Pandaria Classic",
        "WoW",
        Some("wow_classic"),
    ),
    ("diablo-iv", "Diablo IV", "Fen", None),
    ("overwatch", "Overwatch", "Pro", None),
    ("hearthstone", "Hearthstone", "WTCG", None),
    ("diablo-immortal", "Diablo Immortal", "ANBS", None),
    (
        "diablo-ii-resurrected",
        "Diablo II: Resurrected",
        "OSI",
        None,
    ),
    ("diablo-iii", "Diablo III", "D3", None),
    (
        "warcraft-iii-reforged",
        "Warcraft III: Reforged",
        "W3",
        None,
    ),
    (
        "warcraft-ii-remastered",
        "Warcraft II: Remastered",
        "W2R",
        None,
    ),
    (
        "warcraft-i-remastered",
        "Warcraft I: Remastered",
        "W1R",
        None,
    ),
    ("starcraft-remastered", "StarCraft: Remastered", "S1", None),
    ("starcraft-ii", "StarCraft II", "S2", None),
    ("heroes-of-the-storm", "Heroes of the Storm", "Hero", None),
    ("warcraft-rumble", "Warcraft Rumble", "GRY", None),
    (
        "blizzard-arcade-collection",
        "Blizzard Arcade Collection",
        "RTRO",
        None,
    ),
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

/// The pictures of a game that are in `folder`.
fn artwork(folder: &Path, id: &str) -> Artwork {
    let file = |name: &str| Some(folder.join(id).join(name)).filter(|f| f.is_file());
    Artwork {
        hero: file("hero.jpg"),
        tile: file("card.jpg"),
        logo: file("logo.png"),
    }
}

/// Every game of the catalogue, with the pictures there are so far.
fn load(folder: &Path) -> Vec<Game> {
    GAMES
        .iter()
        .map(|&(id, title, ..)| Game {
            id: id.into(),
            title: title.into(),
            description: String::new(),
            artwork: artwork(folder, id),
            installed_version: None,
            state: State::Unavailable,
            size: 0,
            size_high_res: None,
            protons: Vec::new(),
            proton: None,
        })
        .collect()
}

/// What is known of the catalogue, shared with the download.
#[derive(Default)]
pub struct Shelf {
    games: Vec<Game>,
    /// The pictures of the engine's own games, by the engine's id.
    own: Vec<(&'static str, Artwork)>,
    /// Cards still to come, and the most there have been. `None` until known.
    cards: Option<(usize, usize)>,
    /// Nothing is being downloaded.
    idle: bool,
}

impl Shelf {
    /// Looks again at what is in `folder`.
    fn read(&mut self, folder: &Path) {
        self.games = load(folder);
        self.own = OWN
            .iter()
            .map(|own| (own.1, artwork(folder, own.0)))
            .collect();
    }

    fn left(&mut self, left: usize) {
        let most = self.cards.map_or(left, |(_, most)| most.max(left));
        self.cards = Some((left, most));
    }

    /// Every card that could come has come.
    pub fn settled(&self) -> bool {
        self.idle || self.cards.is_some_and(|(left, _)| left == 0)
    }

    /// How much of the cards has arrived, from 0 to 1.
    pub fn progress(&self) -> f32 {
        match self.cards {
            Some((left, most)) if most > 0 => (most - left) as f32 / most as f32,
            _ => 0.0,
        }
    }
}

pub type Shared = Arc<Mutex<Shelf>>;

/// An engine with the catalogue after its own games. The engine ignores what it
/// is told about games it does not know.
pub struct Catalogued {
    engine: Arc<dyn Backend>,
    shelf: Shared,
}

/// How often a download that did not end well is tried again, and how soon.
const ATTEMPTS: usize = 20;
const PAUSE: Duration = Duration::from_secs(30);

impl Catalogued {
    pub fn new(engine: Arc<dyn Backend>, folder: Option<&Path>) -> Self {
        let mut shelf = Shelf {
            idle: true,
            ..Shelf::default()
        };
        if let Some(folder) = folder {
            shelf.read(folder);
        }
        Self {
            engine,
            shelf: Arc::new(Mutex::new(shelf)),
        }
    }

    pub fn shelf(&self) -> Shared {
        self.shelf.clone()
    }

    /// Gets in the background the pictures that `folder` lacks. Each game shows
    /// its own as soon as they arrive.
    pub fn fill(&self, folder: PathBuf, fetch: fn(&Path, &Shared) -> Result<bool, String>) {
        if std::fs::read_to_string(folder.join(MARK)).is_ok_and(|mark| mark == stamp()) {
            return;
        }
        let shelf = self.shelf.clone();
        shelf.lock().unwrap().idle = false;
        std::thread::spawn(move || {
            for _ in 0..ATTEMPTS {
                let result = fetch(&folder, &shelf);
                shelf.lock().unwrap().idle = true;
                match result {
                    Ok(true) => break,
                    Ok(false) => {}
                    Err(error) => {
                        eprintln!("afk-ui: no se han podido descargar las imágenes: {error}")
                    }
                }
                std::thread::sleep(PAUSE);
            }
        });
    }
}

impl Backend for Catalogued {
    fn snapshot(&self) -> Snapshot {
        let mut snapshot = self.engine.snapshot();
        let shelf = self.shelf.lock().unwrap();
        for game in &mut snapshot.games {
            if let Some((_, own)) = shelf.own.iter().find(|own| own.0 == game.id) {
                dress(&mut game.artwork, own);
            }
        }
        snapshot.games.extend(shelf.games.iter().cloned());
        snapshot
    }

    fn send(&self, command: Command) {
        self.engine.send(command);
    }
}

/// Gives one of the engine's games the pictures it lacks.
fn dress(artwork: &mut Artwork, own: &Artwork) {
    for (picture, own) in [
        (&mut artwork.hero, &own.hero),
        (&mut artwork.logo, &own.logo),
        (&mut artwork.tile, &own.tile),
    ] {
        if picture.is_none() {
            picture.clone_from(own);
        }
    }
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

fn is_own(folder: &str) -> bool {
    OWN.iter().any(|own| own.0 == folder)
}

/// Downloads from Blizzard the pictures that `to` lacks, cut to the sizes the
/// interface draws. Returns whether they are all there.
pub fn fetch(to: &Path, shelf: &Shared) -> Result<bool, String> {
    let own = OWN
        .iter()
        .map(|&(folder, _, product, version)| (folder, product, Some(version)));
    let rest = GAMES
        .iter()
        .map(|&(folder, _, product, version)| (folder, product, version));
    let wanted: Vec<afk_engine::Wanted> = own
        .chain(rest)
        .map(|(folder, product, version)| afk_engine::Wanted {
            folder,
            product,
            version,
        })
        .collect();
    let (folder, kept) = (to.to_owned(), shelf.clone());
    let keep = move |picture: afk_engine::Picture| {
        cut(&picture, &folder.join(picture.folder))?;
        let mut shelf = kept.lock().unwrap();
        if is_own(picture.folder) {
            // One at a time, by the lock: it takes two of the pictures.
            own_card(&folder.join(picture.folder))?;
        }
        shelf.read(&folder);
        Ok(())
    };
    let whole = afk_engine::fetch_artwork(
        &Default::default(),
        "eu",
        &wanted,
        |folder, name| urgency(to, folder, name),
        keep,
        |left| shelf.lock().unwrap().left(left),
    )
    .map_err(|error| match error {
        afk_engine::Error::Failed(message) => message,
        afk_engine::Error::Paused => "descarga interrumpida".into(),
    })?;
    if whole {
        std::fs::create_dir_all(to)
            .and_then(|()| std::fs::write(to.join(MARK), stamp()))
            .map_err(|e| format!("{}: {e}", to.display()))?;
        // Left by versions that kept them.
        let _ = std::fs::remove_dir_all(to.with_extension("originals"));
    }
    Ok(whole)
}

/// The cards go first, then the logos, and the large backgrounds at the end.
/// What is already in `to` is left out.
fn urgency(to: &Path, folder: &str, name: &str) -> Option<u8> {
    let (file, urgency) = match name {
        // The engine's own games make their card of the other two.
        "cover" if is_own(folder) => return None,
        "cover" => ("card.jpg", 0),
        "logo" => ("logo.png", 1),
        _ => ("hero.jpg", 2),
    };
    let missing = !to.join(folder).join(file).is_file();
    missing.then_some(if is_own(folder) { 0 } else { urgency })
}

/// Cuts one of Blizzard's pictures to the size the interface draws.
fn cut(picture: &afk_engine::Picture, target: &Path) -> Result<(), String> {
    // Checked against their hash when they arrived.
    let mut reader = image::ImageReader::new(std::io::Cursor::new(&picture.data))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    reader.no_limits();
    let image = reader.decode().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(target).map_err(|e| format!("{}: {e}", target.display()))?;
    match picture.name {
        // Blizzard's covers already carry the logo.
        "cover" => {
            let card = image.resize_to_fill(CARD.0, CARD.1, imageops::FilterType::Lanczos3);
            save(&card.to_rgb8().into(), &target.join("card.jpg"))
        }
        "logo" => {
            let logo = fit(&trim(&image.to_rgba8()), LOGO);
            save(&logo.into(), &target.join("logo.png"))
        }
        _ => {
            let hero = image.resize_to_fill(HERO.0, HERO.1, imageops::FilterType::Triangle);
            save(&hero.to_rgb8().into(), &target.join("hero.jpg"))
        }
    }
}

/// The catalogue has no cover for these: one is made of the brightest corner of
/// the background, with the logo at its foot.
fn own_card(folder: &Path) -> Result<(), String> {
    let (Some(hero), Some(logo)) = (
        open(&folder.join("hero.jpg"))?,
        open(&folder.join("logo.png"))?,
    ) else {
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

/// A picture already cut, if it is there.
fn open(file: &Path) -> Result<Option<DynamicImage>, String> {
    if !file.is_file() {
        return Ok(None);
    }
    image::open(file)
        .map(Some)
        .map_err(|e| format!("{}: {e}", file.display()))
}

/// Whole or not at all: a file that exists is taken as good.
fn save(image: &DynamicImage, file: &Path) -> Result<(), String> {
    let failed = |e: &dyn std::fmt::Display| format!("{}: {e}", file.display());
    let format = image::ImageFormat::from_path(file).map_err(|e| failed(&e))?;
    let new = file.with_extension("new");
    image
        .save_with_format(&new, format)
        .map_err(|e| failed(&e))?;
    std::fs::rename(&new, file).map_err(|e| failed(&e))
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
            Snapshot {
                account: afk_api::Account::SignedOut,
                games: Vec::new(),
                locations: Vec::new(),
                browser: false,
                upgrade: afk_api::Upgrade::Unknown,
            }
        }
        fn send(&self, _: Command) {}
    }

    /// Stands in for the download.
    fn one_game(to: &Path, shelf: &Shared) -> Result<bool, String> {
        std::fs::create_dir_all(to.join("diablo")).unwrap();
        std::fs::write(to.join("diablo/card.jpg"), "").unwrap();
        std::fs::write(to.join(MARK), stamp()).unwrap();
        shelf.lock().unwrap().read(to);
        Ok(true)
    }

    fn folder(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("afk-{name}-{}", std::process::id()))
    }

    #[test]
    fn games_show_their_card_once_downloaded() {
        let folder = folder("fill");
        let backend = Catalogued::new(Arc::new(Nothing), Some(&folder));
        let cards = || {
            let games = backend.snapshot().games;
            assert_eq!(games.len(), GAMES.len());
            games.iter().filter(|g| g.artwork.tile.is_some()).count()
        };
        assert_eq!(cards(), 0);
        backend.fill(folder.clone(), one_game);
        for _ in 0..500 {
            if backend.shelf().lock().unwrap().settled() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(cards(), 1);
        // A full folder is left alone.
        backend.fill(folder.clone(), |_, _| panic!("downloaded twice"));
        assert!(backend.shelf().lock().unwrap().settled());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn progress_counts_the_cards_that_arrive() {
        let mut shelf = Shelf::default();
        assert_eq!((shelf.settled(), shelf.progress()), (false, 0.0));
        shelf.left(4);
        shelf.left(1);
        assert_eq!((shelf.settled(), shelf.progress()), (false, 0.75));
        shelf.left(0);
        assert!(shelf.settled());
    }

    #[test]
    fn what_is_cut_is_not_asked_for_again() {
        let to = folder("catalog");
        let png = |image: RgbaImage| {
            let mut data = std::io::Cursor::new(Vec::new());
            image.write_to(&mut data, image::ImageFormat::Png).unwrap();
            data.into_inner()
        };
        let mut logo = RgbaImage::new(600, 800);
        for x in 100..500 {
            for y in 350..450 {
                logo.put_pixel(x, y, Rgba([255, 255, 255, 255]));
            }
        }
        let wide = RgbaImage::from_pixel(640, 400, Rgba([90, 20, 20, 255]));
        for (folder, name, image) in [
            ("diablo", "cover", &wide),
            ("wow-forever", "logo", &logo),
            ("wow-forever", "hero", &wide),
        ] {
            assert_eq!(urgency(&to, folder, name), Some(0));
            let data = png(image.clone());
            cut(
                &afk_engine::Picture { folder, name, data },
                &to.join(folder),
            )
            .unwrap();
            own_card(&to.join(folder)).unwrap();
            assert_eq!(urgency(&to, folder, name), None);
        }
        assert_eq!(urgency(&to, "wow-forever", "cover"), None);
        assert_eq!(urgency(&to, "diablo", "hero"), Some(2));

        let own = artwork(&to, "wow-forever");
        let size = |file: Option<PathBuf>| image::image_dimensions(file.unwrap()).unwrap();
        assert_eq!((size(own.logo), size(own.tile)), ((880, 220), CARD));
        assert_eq!(size(artwork(&to, "diablo").tile), CARD);
        std::fs::remove_dir_all(to).unwrap();
    }
}
