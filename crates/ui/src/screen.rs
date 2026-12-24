//! Copies the engine's state and the focus into the window. Only what changed
//! is set, so nothing is redrawn without a reason.

use std::collections::HashMap;
use std::rc::Rc;

use afk_api::{Account, Game, Snapshot, State};
use slint::{ComponentHandle, Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, VecModel};

use crate::background::Background;
use crate::nav::{self, Nav, RowKind, Top};
use crate::{art, format, AppWindow, Hint, NoticeData, RowData, TileData};

/// A picture behind everything and its soft copy for the glass.
#[derive(Clone)]
struct Backdrop {
    hero: Image,
    frost: Image,
}

impl Backdrop {
    fn new(picture: &image::RgbaImage) -> Self {
        Backdrop {
            hero: to_slint(picture),
            frost: to_slint(&art::frosted(picture)),
        }
    }
}

/// What a game's images and a choice of background make, told apart.
type Layer = (String, afk_api::Artwork, Background, bool);

struct Art {
    /// The rings in the game's colour, for when it has none.
    rings: Backdrop,
    /// The game's own image for its card.
    /// Whether that image says which game it is.
    tile: Option<Image>,
    rings_tile: Image,
    logo: Option<Image>,
}

fn to_slint(image: &image::RgbaImage) -> Image {
    Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
        image.as_raw(),
        image.width(),
        image.height(),
    ))
}

/// The game's own images, or AFK's drawing for whichever is missing.
fn open(path: &Option<std::path::PathBuf>) -> Option<image::RgbaImage> {
    let path = path.as_ref()?;
    match image::open(path) {
        Ok(i) => Some(i.to_rgba8()),
        Err(e) => {
            eprintln!("afk-ui: {}: {e}", path.display());
            None
        }
    }
}

fn load(game: &Game) -> Art {
    let tile = open(&game.artwork.tile).map(|i| to_slint(&i));
    Art {
        rings: Backdrop::new(&art::backdrop(&game.id, 1280, 800)),
        tile,
        rings_tile: to_slint(&art::backdrop(&game.id, 360, 480)),
        logo: open(&game.artwork.logo).map(|i| to_slint(&i)),
    }
}

pub struct Screen {
    tiles: Rc<VecModel<TileData>>,
    rows: Rc<VecModel<RowData>>,
    hints: Rc<VecModel<Hint>>,
    notices: Rc<VecModel<NoticeData>>,
    art: HashMap<String, (afk_api::Artwork, Rc<Art>)>,
    /// The pictures of the pack already opened.
    pictures: HashMap<(Background, bool), Backdrop>,
    /// The games' own pictures, the last few seen: each is several megabytes.
    heroes: Vec<(std::path::PathBuf, Backdrop)>,
    /// The same, small, for the cards.
    thumbnails: HashMap<Background, Image>,
    /// What is in each art layer, and whether the second one is showing.
    layers: [Option<Layer>; 2],
    second: bool,
}

/// Makes the model equal to `wanted` while keeping its items, so that their
/// animations are not restarted.
fn fill<T: Clone + PartialEq + 'static>(model: &VecModel<T>, wanted: Vec<T>) {
    while model.row_count() > wanted.len() {
        model.remove(model.row_count() - 1);
    }
    for (i, item) in wanted.into_iter().enumerate() {
        match model.row_data(i) {
            Some(old) if old == item => {}
            Some(_) => model.set_row_data(i, item),
            None => model.push(item),
        }
    }
}

struct Status {
    text: String,
    tone: &'static str,
    detail: String,
    progress: Option<f32>,
}

fn status(game: &Game) -> Status {
    let mut s = Status {
        text: String::new(),
        tone: "",
        detail: String::new(),
        progress: None,
    };
    match &game.state {
        State::Unavailable => {
            s.text = "Aún no disponible".into();
            s.detail = "De momento, AFK solo instala y abre WoW: Forever.".into();
        }
        State::NotInstalled => {
            s.text = "Sin instalar".into();
            s.detail = format!("Ocupa {}", format::bytes(game.size));
        }
        State::Working(p) => {
            s.text = format!("{}…", format::phase(p.phase));
            s.detail = format::progress(p);
            s.progress = format::fraction(p);
        }
        State::Paused(p) => {
            s.text = "En pausa".into();
            s.tone = "warn";
            s.detail = format::progress(&afk_api::Progress {
                bytes_per_second: 0,
                ..*p
            });
            s.progress = format::fraction(p);
        }
        State::UpdateAvailable { version, download } => {
            s.text = "Actualización disponible".into();
            s.tone = "warn";
            s.detail = format!("Versión {version}");
            if *download > 0 {
                s.detail += &format!(" · se descargarán {}", format::bytes(*download));
            }
        }
        State::Ready => {
            s.text = "Listo para jugar".into();
            s.tone = "good";
        }
        State::Launching => {
            s.text = "Abriendo…".into();
            s.detail = "La primera vez puede tardar unos minutos.".into();
        }
        State::Running => {
            s.text = "En marcha".into();
            s.tone = "good";
        }
        State::Failed { message, .. } => {
            s.text = "Algo ha fallado".into();
            s.tone = "bad";
            s.detail = message.clone();
        }
    }
    s
}

fn badge(state: &State) -> &'static str {
    match state {
        State::UpdateAvailable { .. } => "Actualizar",
        State::Paused(_) => "En pausa",
        State::Failed { .. } => "Error",
        State::Running => "Abierto",
        _ => "",
    }
}

impl Screen {
    pub fn new(ui: &AppWindow) -> Self {
        let screen = Screen {
            tiles: Rc::default(),
            rows: Rc::default(),
            hints: Rc::default(),
            notices: Rc::default(),
            art: HashMap::new(),
            pictures: HashMap::new(),
            heroes: Vec::new(),
            thumbnails: HashMap::new(),
            layers: [None, None],
            second: false,
        };
        ui.set_tiles(ModelRc::from(screen.tiles.clone()));
        ui.set_panel_rows(ModelRc::from(screen.rows.clone()));
        ui.set_hints(ModelRc::from(screen.hints.clone()));
        ui.set_notices(ModelRc::from(screen.notices.clone()));
        screen
    }

    fn art(&mut self, game: &Game) -> Rc<Art> {
        match self.art.get(&game.id) {
            Some((source, art)) if *source == game.artwork => art.clone(),
            _ => {
                let art = Rc::new(load(game));
                self.art
                    .insert(game.id.clone(), (game.artwork.clone(), art.clone()));
                art
            }
        }
    }

    pub fn show(&mut self, ui: &AppWindow, nav: &Nav, s: &Snapshot) {
        let focused = s.games.iter().find(|g| g.id == nav.backdrop);
        if let Some(game) = focused {
            self.backdrop(ui, game, nav.background);
        }
        self.hero(ui, focused);
        self.capsule(ui, &s.account);
        self.shelf(ui, nav, s);
        self.panel(ui, nav, s);
        self.legend(nav, s);
    }

    /// The game's own picture, if it has one.
    fn own(&mut self, game: &Game) -> Option<Backdrop> {
        let path = game.artwork.hero.as_ref()?;
        if let Some((_, hero)) = self.heroes.iter().find(|(p, _)| p == path) {
            return Some(hero.clone());
        }
        let hero = Backdrop::new(&open(&game.artwork.hero)?);
        if self.heroes.len() == 4 {
            self.heroes.remove(0);
        }
        self.heroes.push((path.clone(), hero.clone()));
        Some(hero)
    }

    fn behind(&mut self, game: &Game, background: Background, wide: bool) -> Backdrop {
        if background == Background::Game {
            if let Some(hero) = self.own(game) {
                return hero;
            }
        }
        let background = background.fallback();
        if let Some(picture) = self.pictures.get(&(background, wide)) {
            return picture.clone();
        }
        if let Some(file) = background.picture(wide) {
            match image::load_from_memory(file) {
                Ok(picture) => {
                    let picture = Backdrop::new(&picture.to_rgba8());
                    self.pictures.insert((background, wide), picture.clone());
                    return picture;
                }
                Err(e) => eprintln!("afk-ui: {}: {e}", background.name()),
            }
        }
        self.art(game).rings.clone()
    }

    /// The game's own card; failing that, the chosen picture.
    fn card(&mut self, game: &Game, background: Background) -> Image {
        let art = self.art(game);
        if let Some(tile) = &art.tile {
            return tile.clone();
        }
        if let Some(thumbnail) = self.thumbnails.get(&background) {
            return thumbnail.clone();
        }
        let Some(file) = background.fallback().picture(false) else {
            return art.rings_tile.clone();
        };
        match image::load_from_memory(file) {
            Ok(picture) => {
                let small = picture.resize_to_fill(360, 480, image::imageops::FilterType::Triangle);
                let thumbnail = to_slint(&small.to_rgba8());
                self.thumbnails.insert(background, thumbnail.clone());
                thumbnail
            }
            Err(e) => {
                eprintln!("afk-ui: {}: {e}", background.name());
                art.rings_tile.clone()
            }
        }
    }

    /// Cross-fades to the new background, in the layer that is not showing.
    fn backdrop(&mut self, ui: &AppWindow, game: &Game, background: Background) {
        let size = ui.window().size();
        // Wider than the Deck's 16:10: a television or a monitor.
        let wide = u64::from(size.width) * 10 > u64::from(size.height) * 17;
        // A picture of the pack is the same whatever the game.
        let own = background == Background::Game && game.artwork.hero.is_some();
        let key: Layer = if !own && background.fallback().picture(wide).is_some() {
            (String::new(), afk_api::Artwork::default(), background, wide)
        } else {
            (game.id.clone(), game.artwork.clone(), background, wide)
        };
        let key = Some(key);
        let first = self.layers == [None, None];
        if self.layers[usize::from(self.second)] == key {
            return;
        }
        let picture = self.behind(game, background, wide);
        let next = !first && !self.second;
        if next {
            ui.set_hero_b(picture.hero);
            ui.set_frost_b(picture.frost);
        } else {
            ui.set_hero_a(picture.hero);
            ui.set_frost_a(picture.frost);
        }
        self.layers[usize::from(next)] = key;
        self.second = next;
        ui.set_hero_mix(if next { 1.0 } else { 0.0 });
    }

    fn hero(&mut self, ui: &AppWindow, game: Option<&Game>) {
        let Some(game) = game else {
            ui.set_game_title("AFK".into());
            ui.set_status("No hay juegos disponibles".into());
            return;
        };
        let art = self.art(game);
        ui.set_game_title(game.title.as_str().into());
        ui.set_has_logo(art.logo.is_some());
        ui.set_game_logo(art.logo.clone().unwrap_or_default());
        let status = status(game);
        ui.set_status(status.text.into());
        ui.set_tone(status.tone.into());
        ui.set_detail(status.detail.into());
        ui.set_show_progress(status.progress.is_some());
        ui.set_progress(status.progress.unwrap_or(0.0));
        ui.set_version(
            game.installed_version
                .as_ref()
                .map_or_else(SharedString::new, |v| format!("· versión {v}").into()),
        );
    }

    fn capsule(&self, ui: &AppWindow, account: &Account) {
        let (name, initial, warning) = match account {
            Account::SignedIn { name, .. } => {
                let name = name.clone().unwrap_or_default();
                let initial = name
                    .chars()
                    .next()
                    .map_or("✓".into(), |c| c.to_uppercase().to_string());
                (name, initial, false)
            }
            Account::SignedOut => ("Sin sesión".into(), "?".into(), false),
            Account::SigningIn => ("Iniciando…".into(), "…".into(), false),
            Account::Expired => ("Sesión caducada".into(), "!".into(), true),
            Account::Failed(_) => ("Sin sesión".into(), "!".into(), true),
        };
        ui.set_account_name(name.into());
        ui.set_initial(initial.into());
        ui.set_account_warning(warning);
    }

    fn shelf(&mut self, ui: &AppWindow, nav: &Nav, s: &Snapshot) {
        let shelf = Nav::shelf(s);
        let mut tiles = Vec::new();
        for (r, row) in shelf.iter().enumerate() {
            for (c, id) in row.iter().enumerate() {
                let Some(game) = s.games.iter().find(|g| &g.id == id) else {
                    continue;
                };
                let mut data = TileData {
                    row: r as i32,
                    column: c as i32,
                    // A game's own card carries its logo.
                    label: match game.artwork.tile {
                        Some(_) => SharedString::new(),
                        None => game.title.as_str().into(),
                    },
                    art: self.card(game, nav.background),
                    badge: badge(&game.state).into(),
                    ..TileData::default()
                };
                if let State::Working(p) | State::Paused(p) = &game.state {
                    data.busy = true;
                    data.progress = format::fraction(p).unwrap_or(0.0);
                }
                tiles.push(data);
            }
        }
        fill(&self.tiles, tiles);
        let (r, c) = nav.position();
        ui.set_focus_row(r as i32);
        ui.set_focus_column(c as i32);
        ui.set_top_focus(match nav.top {
            None => -1,
            Some(Top::System) => 0,
            Some(Top::Notices) => 1,
            Some(Top::Account) => 2,
        });
        ui.set_unread(nav.notices.unread() as i32);
    }

    fn panel(&self, ui: &AppWindow, nav: &Nav, s: &Snapshot) {
        let view = nav.panel_view(s);
        ui.set_panel_open(view.is_some());
        let view = view.unwrap_or_default();
        let rows = view
            .rows
            .iter()
            .map(|r| RowData {
                label: r.label.as_str().into(),
                value: r.value.as_str().into(),
                primary: r.kind == RowKind::Primary,
                danger: r.kind == RowKind::Danger,
                choice: r.kind == RowKind::Choice,
                enabled: r.enabled,
            })
            .collect();
        fill(&self.rows, rows);
        ui.set_panel_title(view.title.into());
        ui.set_panel_body(view.body.into());
        ui.set_panel_warning(view.warning.into());
        ui.set_panel_focus(view.focus as i32);
        ui.set_panel_about(view.about);
        ui.set_panel_side(view.side);
        let notices = view
            .notices
            .iter()
            .map(|n| NoticeData {
                title: n.title.as_str().into(),
                text: n.text.as_str().into(),
                bad: n.bad,
            })
            .collect();
        fill(&self.notices, notices);
    }

    fn legend(&self, nav: &Nav, s: &Snapshot) {
        let hint = |key: &str, text: &str| Hint {
            key: key.into(),
            text: text.into(),
        };
        let mut hints = Vec::new();
        if nav.panel().is_some() {
            hints.push(hint("accept", "Elegir"));
            hints.push(hint("back", "Volver"));
        } else if let Some(top) = nav.top {
            let label = match top {
                Top::System => "Menú de AFK",
                Top::Notices => "Notificaciones",
                Top::Account => "Cuenta",
            };
            hints.push(hint("accept", label));
        } else {
            if let Some(game) = s.games.iter().find(|g| g.id == nav.tile()) {
                let label = nav::primary_label(game, &s.account);
                if !label.is_empty() {
                    hints.push(hint("accept", label));
                }
                if game.state != State::Unavailable {
                    hints.push(hint("menu", "Opciones"));
                }
            }
            hints.push(hint("system", "AFK"));
        }
        fill(&self.hints, hints);
    }
}
