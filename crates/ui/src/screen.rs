//! Copies the engine's state and the focus into the window. Only what changed
//! is set, so nothing is redrawn without a reason.

use std::rc::Rc;

use afk_api::{Account, Game, Snapshot, State};
use slint::{ComponentHandle, Image, Model, ModelRc, SharedString, VecModel};

use crate::background::Background;
use crate::nav::{self, Nav, RowKind, Step, Top};
use crate::notices::Tone;
use crate::pictures::{Load, Picture, Pictures, Source};
use crate::{format, AppWindow, Hint, NoticeData, RowData, TileData};

pub struct Screen {
    tiles: Rc<VecModel<TileData>>,
    catalog: Rc<VecModel<TileData>>,
    rows: Rc<VecModel<RowData>>,
    hints: Rc<VecModel<Hint>>,
    notices: Rc<VecModel<NoticeData>>,
    pictures: Pictures,
    /// What is in each art layer, and whether the second one is showing.
    layers: [Option<Source>; 2],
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
            catalog: Rc::default(),
            rows: Rc::default(),
            hints: Rc::default(),
            notices: Rc::default(),
            pictures: Pictures::new(),
            layers: [None, None],
            second: false,
        };
        ui.set_tiles(ModelRc::from(screen.tiles.clone()));
        ui.set_catalog(ModelRc::from(screen.catalog.clone()));
        ui.set_panel_rows(ModelRc::from(screen.rows.clone()));
        ui.set_hints(ModelRc::from(screen.hints.clone()));
        ui.set_notices(ModelRc::from(screen.notices.clone()));
        screen
    }

    /// Takes in the pictures that are ready. Returns whether there were any.
    pub fn collect(&mut self) -> bool {
        self.pictures.collect()
    }

    /// Everything asked for so far can be shown.
    pub fn settled(&self) -> bool {
        self.pictures.settled()
    }

    /// Waits for everything asked for.
    pub fn finish(&mut self) {
        self.pictures.finish();
    }

    pub fn show(&mut self, ui: &AppWindow, nav: &Nav, s: &Snapshot) {
        if let Some(game) = s.games.iter().find(|g| g.id == nav.backdrop) {
            self.backdrop(ui, game, nav.background);
        }
        self.hero(ui, nav, s);
        self.capsule(ui, &s.account);
        self.shelf(ui, nav, s);
        self.catalog(ui, nav, s);
        self.panel(ui, nav, s);
        self.legend(nav, s);
    }

    /// The first of these that can be opened. `None` while it is on its way.
    fn first(&mut self, sources: impl IntoIterator<Item = Source>) -> Option<(Source, Picture)> {
        for source in sources {
            match self.pictures.get(&source) {
                Load::Ready(picture) => return Some((source, picture)),
                Load::Waiting => return None,
                Load::Failed => {}
            }
        }
        None
    }

    /// The game's own card; failing that, the chosen background. Says whether
    /// it is its own, which carries its name.
    fn card(&mut self, game: &Game, background: Background) -> (Image, bool) {
        let own = game.artwork.tile.clone().map(Source::File);
        let stand_in = match background.fallback() {
            Background::Rings => Source::RingsCard(game.id.clone()),
            picture => Source::PackCard(picture),
        };
        match self.first(own.into_iter().chain([stand_in])) {
            Some((source, picture)) => (picture.image, matches!(source, Source::File(_))),
            None => (Image::default(), false),
        }
    }

    /// Cross-fades to the new background, in the layer that is not showing.
    /// Until it is ready, the one before stays.
    fn backdrop(&mut self, ui: &AppWindow, game: &Game, background: Background) {
        let size = ui.window().size();
        // Wider than the Deck's 16:10: a television or a monitor.
        let wide = u64::from(size.width) * 10 > u64::from(size.height) * 17;
        let own = game.artwork.hero.clone().map(Source::Hero);
        let stand_in = match background.fallback() {
            Background::Rings => Source::Rings(game.id.clone()),
            picture => Source::Pack(picture, wide),
        };
        let own = own.filter(|_| background == Background::Game);
        let Some((source, picture)) = self.first(own.into_iter().chain([stand_in])) else {
            return;
        };
        let first = self.layers == [None, None];
        let source = Some(source);
        if self.layers[usize::from(self.second)] == source {
            return;
        }
        let next = !first && !self.second;
        if next {
            ui.set_hero_b(picture.image);
            ui.set_frost_b(picture.frost);
        } else {
            ui.set_hero_a(picture.image);
            ui.set_frost_a(picture.frost);
        }
        self.layers[usize::from(next)] = source;
        self.second = next;
        ui.set_hero_mix(if next { 1.0 } else { 0.0 });
    }

    fn hero(&mut self, ui: &AppWindow, nav: &Nav, s: &Snapshot) {
        let Some(game) = nav.focused(s) else {
            let empty = !s.games.iter().any(nav::on_shelf);
            ui.set_game_title(
                match empty {
                    true => "Tu biblioteca está vacía",
                    false => "Añadir un juego",
                }
                .into(),
            );
            ui.set_has_logo(false);
            ui.set_status("Catálogo de Battle.net".into());
            ui.set_tone("".into());
            ui.set_detail("Elige un juego para instalarlo en esta consola.".into());
            ui.set_show_progress(false);
            ui.set_version("".into());
            return;
        };
        let logo = game.artwork.logo.clone().map(Source::File);
        let logo = self.first(logo).map(|(_, picture)| picture.image);
        ui.set_game_title(game.title.as_str().into());
        ui.set_has_logo(logo.is_some());
        ui.set_game_logo(logo.unwrap_or_default());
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

    /// A game's card, on the shelf or in the catalogue.
    fn tile(&mut self, game: &Game, (r, c): (usize, usize), background: Background) -> TileData {
        let (art, own) = self.card(game, background);
        let mut data = TileData {
            row: r as i32,
            column: c as i32,
            label: match own {
                true => SharedString::new(),
                false => game.title.as_str().into(),
            },
            art,
            badge: badge(&game.state).into(),
            ..TileData::default()
        };
        if let State::Working(p) | State::Paused(p) = &game.state {
            data.busy = true;
            data.progress = format::fraction(p).unwrap_or(0.0);
        }
        data
    }

    fn shelf(&mut self, ui: &AppWindow, nav: &Nav, s: &Snapshot) {
        let mut tiles = Vec::new();
        for (r, row) in Nav::shelf(s).iter().enumerate() {
            for (c, id) in row.iter().enumerate() {
                tiles.push(match s.games.iter().find(|g| &g.id == id) {
                    Some(game) => self.tile(game, (r, c), nav.background),
                    None => TileData {
                        row: r as i32,
                        column: c as i32,
                        add: true,
                        ..TileData::default()
                    },
                });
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

    /// Filled even while it is closed, to have its cards ready.
    fn catalog(&mut self, ui: &AppWindow, nav: &Nav, s: &Snapshot) {
        let mut tiles = Vec::new();
        for (i, game) in s.games.iter().enumerate() {
            let place = (i / nav::COLUMNS, i % nav::COLUMNS);
            let mut tile = self.tile(game, place, nav.background);
            tile.dimmed = game.state == State::Unavailable;
            if tile.badge.is_empty() {
                tile.badge = match game.state {
                    State::Unavailable => "",
                    State::NotInstalled => "Disponible",
                    State::Working(_) => "Instalando",
                    _ => "Instalado",
                }
                .into();
            }
            tiles.push(tile);
        }
        fill(&self.catalog, tiles);
        let (r, c) = nav.pick_position();
        ui.set_pick_row(r as i32);
        ui.set_pick_column(c as i32);
        ui.set_catalog_open(nav.catalog_open());
        ui.set_choosing(nav.choosing());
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
        ui.set_setup_step(view.step.map_or(0, |step| step as i32));
        ui.set_setup_steps(Step::COUNT as i32);
        let notices = view
            .notices
            .iter()
            .map(|n| NoticeData {
                title: n.title.as_str().into(),
                text: n.text.as_str().into(),
                tone: match n.tone {
                    Tone::News => "",
                    Tone::Good => "good",
                    Tone::Bad => "bad",
                }
                .into(),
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
        if let Some(panel) = nav.panel() {
            hints.push(hint("accept", "Elegir"));
            if *panel != nav::Panel::Setup(Step::Welcome) {
                hints.push(hint("back", "Volver"));
            }
        } else if nav.catalog_open() {
            match nav.focused(s) {
                Some(g) if g.state == State::NotInstalled => {
                    hints.push(hint("accept", "Instalar"));
                }
                Some(g) if nav::on_shelf(g) => {
                    hints.push(hint("accept", "Ver en tu biblioteca"));
                }
                _ => {}
            }
            let back = if nav.choosing() {
                "Más tarde"
            } else {
                "Volver"
            };
            hints.push(hint("back", back));
        } else if let Some(top) = nav.top {
            let label = match top {
                Top::System => "Menú de AFK",
                Top::Notices => "Notificaciones",
                Top::Account => "Cuenta",
            };
            hints.push(hint("accept", label));
        } else {
            if nav.tile() == nav::ADD {
                hints.push(hint("accept", "Ver el catálogo"));
            }
            if let Some(game) = nav.focused(s) {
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
