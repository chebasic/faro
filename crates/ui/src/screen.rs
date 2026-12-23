//! Copies the engine's state and the focus into the window. Only what changed
//! is set, so nothing is redrawn without a reason.

use std::collections::HashMap;
use std::rc::Rc;

use faro_api::{Account, Game, Snapshot, State};
use slint::{Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, VecModel};

use crate::nav::{self, Nav, RowKind, Tile};
use crate::{art, format, AppWindow, Hint, RowData, TileData};

struct Art {
    hero: Image,
    frost: Image,
    tile: Image,
    logo: Option<Image>,
}

fn to_slint(image: &image::RgbaImage) -> Image {
    Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
        image.as_raw(),
        image.width(),
        image.height(),
    ))
}

/// The game's own images, or Faro's drawing for whichever is missing.
fn load(game: &Game) -> Art {
    let open = |path: &Option<std::path::PathBuf>| {
        let path = path.as_ref()?;
        match image::open(path) {
            Ok(i) => Some(i.to_rgba8()),
            Err(e) => {
                eprintln!("faro-ui: {}: {e}", path.display());
                None
            }
        }
    };
    let hero = open(&game.artwork.hero).unwrap_or_else(|| art::landscape(&game.id, 1280, 800));
    let tile = open(&game.artwork.tile).unwrap_or_else(|| art::landscape(&game.id, 352, 212));
    Art {
        frost: to_slint(&art::frosted(&hero)),
        hero: to_slint(&hero),
        tile: to_slint(&tile),
        logo: open(&game.artwork.logo).map(|i| to_slint(&i)),
    }
}

pub struct Screen {
    tiles: Rc<VecModel<TileData>>,
    rows: Rc<VecModel<RowData>>,
    hints: Rc<VecModel<Hint>>,
    art: HashMap<String, (faro_api::Artwork, Rc<Art>)>,
    /// Game in each art layer, and whether the second one is showing.
    layers: [Option<(String, faro_api::Artwork)>; 2],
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
            s.detail = format::progress(&faro_api::Progress {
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
            art: HashMap::new(),
            layers: [None, None],
            second: false,
        };
        ui.set_tiles(ModelRc::from(screen.tiles.clone()));
        ui.set_panel_rows(ModelRc::from(screen.rows.clone()));
        ui.set_hints(ModelRc::from(screen.hints.clone()));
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
            self.backdrop(ui, game);
        }
        self.hero(ui, focused);
        self.capsule(ui, &s.account);
        self.shelf(ui, nav, s);
        self.panel(ui, nav, s);
        self.legend(nav, s);
    }

    /// Cross-fades to the game's art, in the layer that is not showing.
    fn backdrop(&mut self, ui: &AppWindow, game: &Game) {
        let key = Some((game.id.clone(), game.artwork.clone()));
        let first = self.layers == [None, None];
        if self.layers[usize::from(self.second)] == key {
            return;
        }
        let art = self.art(game);
        let next = !first && !self.second;
        if next {
            ui.set_hero_b(art.hero.clone());
            ui.set_frost_b(art.frost.clone());
        } else {
            ui.set_hero_a(art.hero.clone());
            ui.set_frost_a(art.frost.clone());
        }
        self.layers[usize::from(next)] = key;
        self.second = next;
        ui.set_hero_mix(if next { 1.0 } else { 0.0 });
    }

    fn hero(&mut self, ui: &AppWindow, game: Option<&Game>) {
        let Some(game) = game else {
            ui.set_game_title("Faro".into());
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
            for (c, tile) in row.iter().enumerate() {
                let mut data = TileData {
                    row: r as i32,
                    column: c as i32,
                    ..TileData::default()
                };
                let (kind, label) = match tile {
                    Tile::Game(id) => {
                        if let Some(game) = s.games.iter().find(|g| &g.id == id) {
                            data.art = self.art(game).tile.clone();
                            data.badge = badge(&game.state).into();
                            if let State::Working(p) | State::Paused(p) = &game.state {
                                data.busy = true;
                                data.progress = format::fraction(p).unwrap_or(0.0);
                            }
                            data.label = game.title.as_str().into();
                        }
                        ("game", None)
                    }
                    Tile::Account => ("account", Some("Cuenta")),
                    Tile::Settings => ("settings", Some("Ajustes")),
                    Tile::About => ("about", Some("Acerca de")),
                    Tile::Quit => ("quit", Some("Salir")),
                };
                data.kind = kind.into();
                if let Some(label) = label {
                    data.label = label.into();
                }
                tiles.push(data);
            }
        }
        fill(&self.tiles, tiles);
        let (r, c) = nav.position();
        ui.set_columns(shelf.iter().map(Vec::len).max().unwrap_or(1) as i32);
        ui.set_focus_row(r as i32);
        ui.set_focus_column(c as i32);
        ui.set_on_capsule(nav.on_capsule);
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
        } else if nav.on_capsule {
            hints.push(hint("accept", "Cuenta"));
        } else if let Tile::Game(id) = nav.tile() {
            if let Some(game) = s.games.iter().find(|g| &g.id == id) {
                let label = nav::primary_label(game, &s.account);
                if !label.is_empty() {
                    hints.push(hint("accept", label));
                }
                // While working, A already opens the options.
                if !matches!(game.state, State::Working(_)) {
                    hints.push(hint("menu", "Opciones"));
                }
            }
        } else {
            hints.push(hint("accept", "Abrir"));
            hints.push(hint("menu", "Ajustes"));
        }
        fill(&self.hints, hints);
    }
}
