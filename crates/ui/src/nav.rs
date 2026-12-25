//! What has focus, which panel is open and what each button does. Pure: it
//! reads a [`Snapshot`] and returns [`Effect`]s, so it is tested without a
//! window.

use std::path::PathBuf;

use afk_api::{Account, Command, Game, Location, Region, Snapshot, State, Upgrade};

use crate::background::Background;
use crate::format;
use crate::notices::{Notice, Notices, Tone};

/// The last card of the shelf, which opens the catalogue. No game is called so.
pub const ADD: &str = "+";
/// Cards in a row of the catalogue.
pub const COLUMNS: usize = 7;

/// Value sent to the engine and name shown.
pub const LANGUAGES: &[(&str, &str)] = &[
    ("esES", "Español (España)"),
    ("esMX", "Español (Latinoamérica)"),
    ("enUS", "English"),
    ("frFR", "Français"),
    ("deDE", "Deutsch"),
    ("ptBR", "Português (Brasil)"),
    ("ruRU", "Русский"),
    ("koKR", "한국어"),
    ("zhTW", "繁體中文"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input {
    Up,
    Down,
    Left,
    Right,
    Accept,
    Back,
    /// The focused game's options.
    Menu,
    /// AFK's own menu.
    System,
}

/// What can be focused above the shelf, from left to right.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Top {
    System,
    Notices,
    Account,
}

impl Top {
    fn panel(self) -> Panel {
        match self {
            Top::System => Panel::System,
            Top::Notices => Panel::Notices,
            Top::Account => Panel::Account,
        }
    }
}

/// The first steps, before the first game is picked in the catalogue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Welcome,
    Checks,
    Connect,
}

impl Step {
    /// How many there are, with the catalogue.
    pub const COUNT: usize = 4;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Panel {
    Setup(Step),
    /// Everything that is AFK's and not a game's.
    System,
    /// What happened while the user was not looking.
    Notices,
    GameMenu(String),
    Install(String),
    ConfirmCancel(String),
    Account,
    ConfirmSignOut,
    Settings,
    /// New versions of AFK.
    Upgrade,
    About,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowId {
    Play,
    Install,
    Update,
    Verify,
    Proton,
    Pause,
    Resume,
    Cancel,
    Retry,
    Location,
    Language,
    HighRes,
    StartInstall,
    Region,
    SignIn,
    AbortSignIn,
    /// Opens the panel about new versions of AFK.
    Upgrades,
    CheckUpgrade,
    Upgrade,
    Restart,
    AutoUpgrade,
    /// Says that something is being waited for. It does nothing.
    Waiting,
    /// On to the next of the first steps.
    Next,
    SignOut,
    Yes,
    No,
    ReduceMotion,
    Background,
    ClearNotices,
    Account,
    Settings,
    About,
    Quit,
    Close,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    Button,
    Primary,
    Danger,
    /// Left and right change its value.
    Choice,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub id: RowId,
    pub kind: RowKind,
    pub label: String,
    pub value: String,
    /// A disabled row is shown but never takes focus.
    pub enabled: bool,
}

fn row(id: RowId, kind: RowKind, label: impl Into<String>) -> Row {
    Row {
        id,
        kind,
        label: label.into(),
        value: String::new(),
        enabled: true,
    }
}

fn choice(id: RowId, label: &str, value: impl Into<String>) -> Row {
    Row {
        value: value.into(),
        ..row(id, RowKind::Choice, label)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PanelView {
    pub title: String,
    pub body: String,
    /// Shown apart, to explain why something cannot be done or went wrong.
    pub warning: String,
    pub rows: Vec<Row>,
    pub focus: usize,
    /// Slint's licence asks for its badge on an "about" screen.
    pub about: bool,
    /// A sheet on the side.
    pub side: bool,
    /// Which of the first steps this is.
    pub step: Option<usize>,
    pub notices: Vec<Notice>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    Send(Command),
    Quit,
    /// Closes AFK and opens it again.
    Restart,
    SavePreferences,
}

#[derive(Debug, Clone)]
struct Open {
    panel: Panel,
    focus: RowId,
    index: usize,
}

#[derive(Debug, Clone)]
pub struct Nav {
    /// The focused game, or [`ADD`].
    tile: String,
    /// The catalogue is open.
    catalog: bool,
    /// The game focused in the catalogue, and where.
    pick: String,
    pick_position: (usize, usize),
    /// The catalogue is the last of the first steps.
    choosing: bool,
    /// A game about to join the shelf, to be focused then.
    arriving: Option<String>,
    /// The first steps are done, or were skipped.
    pub welcomed: bool,
    pub notices: Notices,
    /// Where the tile was, in case it disappears.
    position: (usize, usize),
    /// Focus is above the shelf.
    pub top: Option<Top>,
    panels: Vec<Open>,
    /// The game whose art fills the screen.
    pub backdrop: String,
    pub region: Region,
    pub reduce_motion: bool,
    /// New versions of AFK are downloaded without asking.
    pub auto_upgrade: bool,
    /// What is behind everything.
    pub background: Background,
    location: PathBuf,
    language: usize,
    high_res: bool,
}

impl Nav {
    pub fn new(snapshot: &Snapshot) -> Self {
        let mut nav = Nav {
            tile: Self::shelf(snapshot)[0][0].clone(),
            catalog: false,
            pick: String::new(),
            pick_position: (0, 0),
            choosing: false,
            arriving: None,
            welcomed: false,
            notices: Notices::default(),
            position: (0, 0),
            top: None,
            panels: Vec::new(),
            backdrop: String::new(),
            region: Region::Eu,
            reduce_motion: false,
            auto_upgrade: true,
            background: Background::default(),
            location: PathBuf::new(),
            language: 0,
            high_res: false,
        };
        nav.sync(snapshot);
        nav
    }

    /// The cards, in one row that scrolls: the user's games, and one to add more.
    pub fn shelf(snapshot: &Snapshot) -> Vec<Vec<String>> {
        let games = snapshot.games.iter().filter(|g| on_shelf(g));
        vec![games
            .map(|g| g.id.clone())
            .chain([ADD.to_string()])
            .collect()]
    }

    /// Every game, in rows.
    pub fn catalog(snapshot: &Snapshot) -> Vec<Vec<String>> {
        let games: Vec<String> = snapshot.games.iter().map(|g| g.id.clone()).collect();
        games.chunks(COLUMNS).map(<[String]>::to_vec).collect()
    }

    pub fn catalog_open(&self) -> bool {
        self.catalog
    }

    /// The catalogue is open to pick the first game.
    pub fn choosing(&self) -> bool {
        self.catalog && self.choosing
    }

    pub fn pick_position(&self) -> (usize, usize) {
        self.pick_position
    }

    /// The game that is focused, in the catalogue or on the shelf.
    pub fn focused<'a>(&self, s: &'a Snapshot) -> Option<&'a Game> {
        game(s, if self.catalog { &self.pick } else { &self.tile })
    }

    /// Whether to begin with the first steps.
    pub fn is_new(&self, s: &Snapshot) -> bool {
        !self.welcomed && s.account == Account::SignedOut && !s.games.iter().any(on_shelf)
    }

    pub fn open_catalog(&mut self, s: &Snapshot) {
        self.panels.clear();
        self.top = None;
        self.catalog = true;
        self.pick.clear();
        self.pick_position = (0, 0);
        self.sync(s);
    }

    fn close_catalog(&mut self) {
        self.catalog = false;
        self.choosing = false;
    }

    pub fn setup(&mut self, step: Step, s: &Snapshot) {
        self.panels.clear();
        self.open(Panel::Setup(step), s);
    }

    fn next_step(&mut self, step: Step, s: &Snapshot) -> Vec<Effect> {
        match step {
            Step::Welcome => self.setup(Step::Checks, s),
            Step::Checks => self.setup(Step::Connect, s),
            Step::Connect => {
                self.open_catalog(s);
                self.choosing = true;
                self.welcomed = true;
                return vec![Effect::SavePreferences];
            }
        }
        Vec::new()
    }

    pub fn tile(&self) -> &str {
        &self.tile
    }

    /// Row and column of the focused card.
    pub fn position(&self) -> (usize, usize) {
        self.position
    }

    pub fn panel(&self) -> Option<&Panel> {
        self.panels.last().map(|o| &o.panel)
    }

    /// Keeps focus valid after the engine's state changed.
    pub fn sync(&mut self, s: &Snapshot) {
        self.notices.observe(s, self.auto_upgrade);
        let shelf = Self::shelf(s);
        if let Some(game) = self.arriving.take_if(|game| find(&shelf, game).is_some()) {
            self.tile = game;
        }
        settle(&shelf, &mut self.tile, &mut self.position);
        if self.catalog {
            settle(&Self::catalog(s), &mut self.pick, &mut self.pick_position);
        }
        if let Some(game) = self.focused(s) {
            self.backdrop = game.id.clone();
        }
        if !s.games.iter().any(|g| g.id == self.backdrop) {
            self.backdrop = s.games.first().map_or(String::new(), |g| g.id.clone());
        }
        if !s.locations.iter().any(|l| l.path == self.location) {
            if let Some(l) = s.locations.first() {
                self.location = l.path.clone();
            }
        }
        self.panels.retain(|o| applies(&o.panel, s));
        if let Some(rows) = self.panel().cloned().map(|p| self.content(&p, s).rows) {
            let open = self.panels.last_mut().expect("a panel is open");
            open.index = focused(&rows, open.focus, open.index);
            // A row that is about to appear keeps being wanted.
            if !matches!(open.focus, RowId::Close | RowId::Waiting) {
                open.focus = rows.get(open.index).map_or(open.focus, |r| r.id);
            }
        }
    }

    pub fn open(&mut self, panel: Panel, s: &Snapshot) {
        let rows = self.content(&panel, s).rows;
        let preferred = match &panel {
            Panel::Install(_) => Some(RowId::StartInstall),
            // The harmless answer.
            Panel::ConfirmCancel(_) | Panel::ConfirmSignOut => Some(RowId::No),
            Panel::Account | Panel::Setup(Step::Connect) => Some(RowId::SignIn),
            _ => None,
        };
        let index = preferred
            .and_then(|id| rows.iter().position(|r| r.id == id && r.enabled))
            .or_else(|| rows.iter().position(|r| r.enabled))
            .unwrap_or(0);
        let focus = rows.get(index).map_or(RowId::Close, |r| r.id);
        if panel == Panel::Notices {
            self.notices.read();
        }
        self.panels.push(Open {
            panel,
            focus,
            index,
        });
    }

    pub fn panel_view(&self, s: &Snapshot) -> Option<PanelView> {
        let open = self.panels.last()?;
        let mut view = self.content(&open.panel, s);
        view.focus = focused(&view.rows, open.focus, open.index);
        Some(view)
    }

    pub fn input(&mut self, input: Input, s: &Snapshot) -> Vec<Effect> {
        self.sync(s);
        let effects = if !self.panels.is_empty() {
            self.panel_input(input, s)
        } else if self.catalog {
            self.catalog_input(input, s);
            Vec::new()
        } else {
            self.home_input(input, s)
        };
        self.sync(s);
        effects
    }

    /// A touch or click on a card.
    pub fn tap_tile(&mut self, row: usize, column: usize, s: &Snapshot) -> Vec<Effect> {
        let shelf = Self::shelf(s);
        let Some(tile) = shelf.get(row).and_then(|r| r.get(column)) else {
            return Vec::new();
        };
        if !self.panels.is_empty() || self.catalog {
            return Vec::new();
        }
        self.top = None;
        self.tile = tile.clone();
        self.position = (row, column);
        self.input(Input::Accept, s)
    }

    /// A touch or click on a card of the catalogue.
    pub fn tap_pick(&mut self, row: usize, column: usize, s: &Snapshot) -> Vec<Effect> {
        let catalog = Self::catalog(s);
        match catalog.get(row).and_then(|r| r.get(column)) {
            Some(pick) if self.panels.is_empty() && self.catalog => {
                self.pick = pick.clone();
                self.pick_position = (row, column);
                self.input(Input::Accept, s)
            }
            _ => Vec::new(),
        }
    }

    /// A touch or click on a row of the open panel.
    pub fn tap_row(&mut self, index: usize, s: &Snapshot) -> Vec<Effect> {
        let Some(view) = self.panel_view(s) else {
            return Vec::new();
        };
        match view.rows.get(index) {
            Some(r) if r.enabled => {
                let open = self.panels.last_mut().expect("a panel is open");
                open.focus = r.id;
                open.index = index;
                self.input(Input::Accept, s)
            }
            _ => Vec::new(),
        }
    }

    /// A touch or click on something above the shelf.
    pub fn tap_top(&mut self, top: Top, s: &Snapshot) {
        if self.panels.is_empty() && !self.catalog {
            self.top = Some(top);
            self.open(top.panel(), s);
        }
    }

    fn home_input(&mut self, input: Input, s: &Snapshot) -> Vec<Effect> {
        match input {
            Input::Menu => {
                if game(s, &self.tile).is_some_and(|g| g.state != State::Unavailable) {
                    self.open(Panel::GameMenu(self.tile.clone()), s);
                }
                return Vec::new();
            }
            Input::System => {
                self.open(Panel::System, s);
                return Vec::new();
            }
            _ => {}
        }
        if let Some(top) = self.top {
            match input {
                Input::Left => {
                    self.top = Some(match top {
                        Top::Account => Top::Notices,
                        _ => Top::System,
                    })
                }
                Input::Right => {
                    self.top = Some(match top {
                        Top::System => Top::Notices,
                        _ => Top::Account,
                    })
                }
                Input::Down | Input::Back => self.top = None,
                Input::Accept => self.open(top.panel(), s),
                _ => {}
            }
            return Vec::new();
        }
        if input == Input::Up && self.position.0 == 0 {
            self.top = Some(Top::Account);
            return Vec::new();
        }
        if input == Input::Accept {
            return self.activate_tile(s);
        }
        let shelf = Self::shelf(s);
        self.position = step(&shelf, self.position, input);
        self.tile = shelf[self.position.0][self.position.1].clone();
        // Whoever moves away is not brought back.
        self.arriving = None;
        Vec::new()
    }

    fn catalog_input(&mut self, input: Input, s: &Snapshot) {
        match input {
            Input::Back => self.close_catalog(),
            Input::System => self.open(Panel::System, s),
            Input::Menu => {}
            Input::Accept => match game(s, &self.pick) {
                Some(g) if g.state == State::NotInstalled => {
                    self.open(Panel::Install(g.id.clone()), s)
                }
                // It is already there.
                Some(g) if on_shelf(g) => {
                    self.tile = g.id.clone();
                    self.close_catalog();
                }
                _ => {}
            },
            _ => {
                let catalog = Self::catalog(s);
                if !catalog.is_empty() {
                    let (r, c) = step(&catalog, self.pick_position, input);
                    self.pick_position = (r, c);
                    self.pick = catalog[r][c].clone();
                }
            }
        }
    }

    fn activate_tile(&mut self, s: &Snapshot) -> Vec<Effect> {
        if self.tile == ADD {
            self.open_catalog(s);
        }
        let Some(game) = game(s, &self.tile).filter(|_| !self.catalog) else {
            return Vec::new();
        };
        match primary(game, &s.account) {
            Primary::Send(c) => return vec![Effect::Send(c)],
            Primary::Open(panel) => self.open(panel, s),
            Primary::Nothing => {}
        }
        Vec::new()
    }

    fn panel_input(&mut self, input: Input, s: &Snapshot) -> Vec<Effect> {
        let view = self.panel_view(s).expect("a panel is open");
        let index = view.focus;
        let step = |from: usize, forward: bool| {
            let mut i = from;
            loop {
                i = match forward {
                    true if i + 1 < view.rows.len() => i + 1,
                    false if i > 0 => i - 1,
                    _ => return from,
                };
                if view.rows[i].enabled {
                    return i;
                }
            }
        };
        match input {
            Input::Up | Input::Down => {
                let next = step(index, input == Input::Down);
                let open = self.panels.last_mut().expect("a panel is open");
                open.index = next;
                open.focus = view.rows[next].id;
            }
            Input::Left | Input::Right => {
                if let Some(r) = view.rows.get(index) {
                    if r.kind == RowKind::Choice {
                        return self.change(r.id, input == Input::Right, s);
                    }
                }
            }
            Input::Accept => {
                if let Some(r) = view.rows.get(index).filter(|r| r.enabled) {
                    return self.activate_row(r.id, r.kind, s);
                }
            }
            Input::Back | Input::Menu | Input::System => match self.panel() {
                Some(Panel::Setup(step)) => match step {
                    Step::Checks if input == Input::Back => self.setup(Step::Welcome, s),
                    Step::Connect if input == Input::Back => self.setup(Step::Checks, s),
                    _ => {}
                },
                _ => {
                    self.panels.pop();
                }
            },
        }
        Vec::new()
    }

    fn change(&mut self, id: RowId, forward: bool, s: &Snapshot) -> Vec<Effect> {
        let cycle = |i: usize, len: usize| (i + if forward { 1 } else { len - 1 }) % len;
        match id {
            RowId::Location if !s.locations.is_empty() => {
                let i = s
                    .locations
                    .iter()
                    .position(|l| l.path == self.location)
                    .unwrap_or(0);
                self.location = s.locations[cycle(i, s.locations.len())].path.clone();
            }
            RowId::Language => self.language = cycle(self.language, LANGUAGES.len()),
            RowId::HighRes => self.high_res = !self.high_res,
            RowId::Region => {
                const ALL: [Region; 3] = [Region::Eu, Region::Us, Region::Kr];
                let i = ALL.iter().position(|r| *r == self.region).unwrap_or(0);
                self.region = ALL[cycle(i, ALL.len())];
                return vec![Effect::SavePreferences];
            }
            RowId::Background => {
                let all = Background::ALL;
                let i = all.iter().position(|b| *b == self.background).unwrap_or(0);
                self.background = all[cycle(i, all.len())];
                return vec![Effect::SavePreferences];
            }
            RowId::Proton => {
                let Some(Panel::GameMenu(id)) = self.panel() else {
                    return Vec::new();
                };
                let Some(g) = game(s, id) else {
                    return Vec::new();
                };
                let mut all = vec![None];
                all.extend(g.protons.iter().cloned().map(Some));
                // One that is gone can be left, but not picked again.
                if !all.contains(&g.proton) {
                    all.push(g.proton.clone());
                }
                let i = all.iter().position(|p| *p == g.proton).unwrap_or(0);
                return vec![Effect::Send(Command::SetProton {
                    game: g.id.clone(),
                    proton: all[cycle(i, all.len())].clone(),
                })];
            }
            RowId::AutoUpgrade => {
                self.auto_upgrade = !self.auto_upgrade;
                return vec![Effect::SavePreferences];
            }
            RowId::ReduceMotion => {
                self.reduce_motion = !self.reduce_motion;
                return vec![Effect::SavePreferences];
            }
            _ => {}
        }
        Vec::new()
    }

    fn activate_row(&mut self, id: RowId, kind: RowKind, s: &Snapshot) -> Vec<Effect> {
        if kind == RowKind::Choice {
            return self.change(id, true, s);
        }
        let panel = self.panel().cloned().expect("a panel is open");
        let game_id = match &panel {
            Panel::GameMenu(g) | Panel::Install(g) | Panel::ConfirmCancel(g) => g.clone(),
            _ => String::new(),
        };
        if id == RowId::Yes && matches!(panel, Panel::ConfirmCancel(_)) {
            self.notices.cancel(&game_id);
        }
        let mut done = |command: Command| {
            self.panels.clear();
            vec![Effect::Send(command)]
        };
        match id {
            RowId::ClearNotices => self.notices.clear(),
            RowId::Account => self.open(Panel::Account, s),
            RowId::Settings => self.open(Panel::Settings, s),
            RowId::About => self.open(Panel::About, s),
            RowId::Upgrades => self.open(Panel::Upgrade, s),
            RowId::CheckUpgrade => return vec![Effect::Send(Command::CheckUpgrade)],
            RowId::Upgrade => return vec![Effect::Send(Command::Upgrade)],
            RowId::Restart => return vec![Effect::Restart],
            RowId::Quit => return vec![Effect::Quit],
            RowId::Play => {
                if matches!(s.account, Account::SignedIn { .. }) {
                    return done(Command::Play(game_id));
                }
                self.panels.clear();
                self.open(Panel::Account, s);
            }
            RowId::Install => {
                self.panels.clear();
                self.open(Panel::Install(game_id), s);
            }
            RowId::Update => return done(Command::Update(game_id)),
            RowId::Verify => return done(Command::Verify(game_id)),
            RowId::Pause => return done(Command::Pause(game_id)),
            RowId::Resume => return done(Command::Resume(game_id)),
            RowId::Retry => {
                if let Some(State::Failed { retry, .. }) = game(s, &game_id).map(|g| &g.state) {
                    return done(retry.clone());
                }
            }
            RowId::Cancel => self.open(Panel::ConfirmCancel(game_id), s),
            RowId::StartInstall => {
                self.catalog = false;
                self.choosing = false;
                self.arriving = Some(game_id.clone());
                return done(Command::Install {
                    game: game_id,
                    folder: self.location.clone(),
                    region: match s.account {
                        Account::SignedIn { region, .. } => region,
                        _ => self.region,
                    },
                    language: LANGUAGES[self.language].0.into(),
                    high_res: self.high_res,
                });
            }
            RowId::SignIn => {
                // The button goes away; a second press must not cancel.
                if let Some(open) = self.panels.last_mut() {
                    open.focus = match open.panel {
                        Panel::Setup(_) => RowId::Waiting,
                        _ => RowId::Close,
                    };
                }
                return vec![Effect::Send(Command::SignIn(self.region))];
            }
            RowId::AbortSignIn => return vec![Effect::Send(Command::SignOut)],
            RowId::Next => {
                if let Panel::Setup(step) = panel {
                    return self.next_step(step, s);
                }
            }
            RowId::SignOut => self.open(Panel::ConfirmSignOut, s),
            RowId::Yes if panel == Panel::ConfirmSignOut => {
                self.panels.pop();
                return vec![Effect::Send(Command::SignOut)];
            }
            RowId::Yes => return done(Command::Cancel(game_id)),
            RowId::No | RowId::Close => {
                self.panels.pop();
            }
            RowId::Waiting
            | RowId::Location
            | RowId::Language
            | RowId::HighRes
            | RowId::Region
            | RowId::Proton
            | RowId::ReduceMotion
            | RowId::AutoUpgrade
            | RowId::Background => {}
        }
        Vec::new()
    }

    fn content(&self, panel: &Panel, s: &Snapshot) -> PanelView {
        use RowId as Id;
        use RowKind::{Button, Danger, Primary};
        let close = || row(Id::Close, Button, "Cerrar");
        match panel {
            Panel::Setup(step) => self.setup_panel(*step, s),
            Panel::System => PanelView {
                title: "AFK".into(),
                rows: vec![
                    row(Id::Account, Button, "Cuenta"),
                    row(Id::Settings, Button, "Ajustes"),
                    match &s.upgrade {
                        Upgrade::Available { version } | Upgrade::Ready { version } => {
                            row(Id::Upgrades, Button, format!("Actualizar a AFK {version}"))
                        }
                        _ => row(Id::Upgrades, Button, "Actualizaciones de AFK"),
                    },
                    row(Id::About, Button, "Acerca de"),
                    row(Id::Quit, Danger, "Salir"),
                ],
                side: true,
                ..PanelView::default()
            },
            Panel::Notices => {
                let mut rows = Vec::new();
                if !self.notices.list().is_empty() {
                    rows.push(row(Id::ClearNotices, Button, "Borrar avisos"));
                }
                rows.push(close());
                PanelView {
                    title: "Notificaciones".into(),
                    body: if self.notices.list().is_empty() {
                        "No hay avisos.".into()
                    } else {
                        String::new()
                    },
                    rows,
                    side: true,
                    notices: self.notices.list().to_vec(),
                    ..PanelView::default()
                }
            }
            Panel::GameMenu(id) => {
                let Some(g) = game(s, id) else {
                    return PanelView::default();
                };
                let mut rows = Vec::new();
                let mut warning = String::new();
                match &g.state {
                    State::Unavailable => {}
                    State::NotInstalled => rows.push(row(Id::Install, Primary, "Instalar")),
                    State::Working(_) => {
                        rows.push(row(Id::Pause, Primary, "Pausar"));
                        rows.push(row(Id::Cancel, Danger, "Cancelar"));
                    }
                    State::Paused(_) => {
                        rows.push(row(Id::Resume, Primary, "Reanudar"));
                        rows.push(row(Id::Cancel, Danger, "Cancelar"));
                    }
                    State::UpdateAvailable { download, .. } => {
                        let label = match download {
                            0 => "Actualizar".into(),
                            _ => format!("Actualizar ({})", format::bytes(*download)),
                        };
                        rows.push(row(Id::Update, Primary, label));
                        rows.push(row(Id::Verify, Button, "Verificar archivos"));
                    }
                    State::Ready => {
                        rows.push(row(Id::Play, Primary, "Jugar"));
                        rows.push(row(Id::Verify, Button, "Verificar archivos"));
                    }
                    State::Launching | State::Running => {}
                    State::Failed { message, .. } => {
                        warning = message.clone();
                        rows.push(row(Id::Retry, Primary, "Reintentar"));
                        if g.installed_version.is_some() {
                            rows.push(row(Id::Verify, Button, "Verificar archivos"));
                        }
                        rows.push(row(Id::Cancel, Danger, "Descartar"));
                    }
                }
                let playable = match &g.state {
                    State::Ready | State::UpdateAvailable { .. } => true,
                    State::Failed { .. } => g.installed_version.is_some(),
                    _ => false,
                };
                if playable && !(g.protons.is_empty() && g.proton.is_none()) {
                    let gone = g.proton.as_ref().filter(|p| !g.protons.contains(p));
                    if let Some(name) = gone.filter(|_| warning.is_empty()) {
                        warning = format!("«{name}» ya no está en Steam. Elige otro Proton.");
                    }
                    let value = g.proton.as_deref().unwrap_or("Automático");
                    rows.push(choice(Id::Proton, "Compatibilidad", value));
                }
                rows.push(close());
                PanelView {
                    title: g.title.clone(),
                    body: g.description.clone(),
                    warning,
                    rows,
                    ..PanelView::default()
                }
            }
            Panel::Install(id) => {
                let Some(g) = game(s, id) else {
                    return PanelView::default();
                };
                self.install_panel(g, &s.locations)
            }
            Panel::ConfirmCancel(id) => PanelView {
                title: "¿Cancelar la operación?".into(),
                body: format!(
                    "{}: lo que ya se ha descargado se queda en el disco.",
                    game(s, id).map_or("", |g| &g.title)
                ),
                rows: vec![
                    row(Id::No, Button, "No, continuar"),
                    row(Id::Yes, Danger, "Sí, cancelar"),
                ],
                ..PanelView::default()
            },
            Panel::Account => self.account_panel(&s.account),
            Panel::ConfirmSignOut => PanelView {
                title: "¿Cerrar sesión?".into(),
                body: "Para volver a jugar tendrás que iniciar sesión en Battle.net.".into(),
                rows: vec![
                    row(Id::No, Button, "No, mantener la sesión"),
                    row(Id::Yes, Danger, "Cerrar sesión"),
                ],
                ..PanelView::default()
            },
            Panel::Settings => PanelView {
                title: "Ajustes".into(),
                // On the side, so that the background shows as it changes.
                side: true,
                rows: vec![
                    choice(Id::Background, "Fondo", self.background.title()),
                    choice(
                        Id::ReduceMotion,
                        "Reducir movimiento",
                        if self.reduce_motion { "Sí" } else { "No" },
                    ),
                    close(),
                ],
                ..PanelView::default()
            },
            Panel::Upgrade => self.upgrade_panel(s),
            Panel::About => PanelView {
                title: "Acerca de AFK".into(),
                body: format!(
                    "AFK {} es software libre con licencia MIT. No es oficial ni tiene \
                     relación con Blizzard Entertainment.\nLa interfaz usa Slint:",
                    env!("CARGO_PKG_VERSION")
                ),
                rows: vec![close()],
                about: true,
                ..PanelView::default()
            },
        }
    }

    fn upgrade_panel(&self, s: &Snapshot) -> PanelView {
        use RowId as Id;
        use RowKind::{Button, Primary};
        let current = env!("CARGO_PKG_VERSION");
        let check = |label: &str| row(Id::CheckUpgrade, Primary, label);
        let mut body = format!("Tienes AFK {current}.");
        let mut warning = String::new();
        let first = match &s.upgrade {
            Upgrade::Unsupported => {
                warning = "Esta copia no está instalada, así que no se actualiza sola. \
                           Instálala con install-steamdeck.sh."
                    .into();
                None
            }
            Upgrade::Unknown => Some(check("Buscar actualizaciones")),
            Upgrade::Checking => Some(check("Buscando…")),
            Upgrade::Current => {
                body = format!("Tienes AFK {current}, la última versión.");
                Some(check("Buscar de nuevo"))
            }
            Upgrade::Available { version } => {
                body = format!("AFK {version} está disponible. Tienes la {current}.");
                Some(row(Id::Upgrade, Primary, "Descargar"))
            }
            Upgrade::Downloading {
                version,
                done,
                total,
            } => {
                body = format!("AFK {version} está en camino. Tienes la {current}.");
                let percent = done * 100 / total;
                Some(row(
                    Id::Waiting,
                    Button,
                    format!("Descargando… {percent} %"),
                ))
            }
            Upgrade::Ready { version } => {
                body = format!(
                    "AFK {version} está lista. Se usará la próxima vez que abras AFK, o ahora \
                     si lo reinicias. Una descarga en curso quedará en pausa."
                );
                let mut restart = row(Id::Restart, Primary, "Reiniciar AFK");
                // AFK stays until the game closes.
                restart.enabled = !s
                    .games
                    .iter()
                    .any(|g| matches!(g.state, State::Launching | State::Running));
                Some(restart)
            }
            Upgrade::Failed(message) => {
                warning = message.clone();
                Some(check("Reintentar"))
            }
        };
        let mut rows: Vec<Row> = first.into_iter().collect();
        if s.upgrade != Upgrade::Unsupported {
            let value = if self.auto_upgrade { "Sí" } else { "No" };
            rows.push(choice(Id::AutoUpgrade, "Descargar automáticamente", value));
        }
        rows.push(row(Id::Close, Button, "Cerrar"));
        PanelView {
            title: "Actualizaciones de AFK".into(),
            body,
            warning,
            rows,
            ..PanelView::default()
        }
    }

    fn install_panel(&self, g: &Game, locations: &[Location]) -> PanelView {
        let high_res = self.high_res && g.size_high_res.is_some();
        let needed = match g.size_high_res {
            Some(size) if high_res => size,
            _ => g.size,
        };
        let location = locations.iter().find(|l| l.path == self.location);
        let warning = match location {
            None => "No se ha encontrado ningún sitio donde instalar.".into(),
            Some(l) if l.free < needed => format!(
                "No cabe: hacen falta {} y en «{}» quedan {}. Faltan {}.",
                format::bytes(needed),
                l.name,
                format::bytes(l.free),
                format::bytes(needed - l.free),
            ),
            Some(_) => String::new(),
        };
        let mut rows = vec![
            choice(
                RowId::Location,
                "Ubicación",
                location.map_or_else(
                    || "—".into(),
                    |l| format!("{} · {} libres", l.name, format::bytes(l.free)),
                ),
            ),
            choice(RowId::Language, "Idioma", LANGUAGES[self.language].1),
        ];
        if let Some(size) = g.size_high_res {
            let extra = format::bytes(size.saturating_sub(g.size));
            rows.push(choice(
                RowId::HighRes,
                "Texturas HighRes",
                if high_res {
                    format!("Sí · +{extra}")
                } else {
                    "No".into()
                },
            ));
        }
        let mut start = row(
            RowId::StartInstall,
            RowKind::Primary,
            format!("Instalar ({})", format::bytes(needed)),
        );
        start.enabled = warning.is_empty();
        rows.push(start);
        rows.push(row(RowId::Close, RowKind::Button, "Cancelar"));
        PanelView {
            title: format!("Instalar {}", g.title),
            body: match g.protons.is_empty() {
                true => format!("Para jugar te faltará Proton. {GET_PROTON}"),
                false => String::new(),
            },
            warning,
            rows,
            ..PanelView::default()
        }
    }

    fn setup_panel(&self, step: Step, s: &Snapshot) -> PanelView {
        use RowId as Id;
        use RowKind::{Button, Danger, Primary};
        let number = match step {
            Step::Welcome => 1,
            Step::Checks => 2,
            Step::Connect => 3,
        };
        let view = match step {
            Step::Welcome => PanelView {
                title: "Te damos la bienvenida a AFK".into(),
                body: "Tus juegos de Battle.net, sin abrir su aplicación. Comprobaremos la \
                       consola, conectarás tu cuenta y elegirás tu primer juego."
                    .into(),
                warning: "AFK no es oficial. Las condiciones de Blizzard prohíben las \
                          herramientas de terceros no autorizadas: usarlo podría tener \
                          consecuencias para tu cuenta."
                    .into(),
                rows: vec![row(Id::Next, Primary, "Empezar")],
                ..PanelView::default()
            },
            Step::Checks => {
                let notices = checks(s);
                let ready = notices.iter().all(|n| n.tone == Tone::Good);
                let label = match ready {
                    true => "Continuar",
                    false => "Continuar de todos modos",
                };
                PanelView {
                    title: match ready {
                        true => "Todo listo".into(),
                        false => "Falta algo".into(),
                    },
                    rows: vec![row(Id::Next, Primary, label)],
                    notices,
                    ..PanelView::default()
                }
            }
            Step::Connect => {
                let mut view = self.account_panel(&s.account);
                view.rows = match &s.account {
                    Account::SigningIn => vec![
                        row(Id::Waiting, Button, "Esperando a Battle.net…"),
                        row(Id::AbortSignIn, Danger, "Cancelar el inicio"),
                    ],
                    Account::SignedIn { .. } => {
                        view.title = "Cuenta conectada".into();
                        vec![row(Id::Next, Primary, "Elegir un juego")]
                    }
                    _ => {
                        if s.account == Account::SignedOut {
                            view.title = "Conecta tu cuenta".into();
                        }
                        let mut rows = view.rows;
                        rows.retain(|r| r.id != Id::Close);
                        rows.push(row(Id::Next, Button, "Más tarde"));
                        rows
                    }
                };
                view
            }
        };
        PanelView {
            step: Some(number),
            ..view
        }
    }

    fn account_panel(&self, account: &Account) -> PanelView {
        use RowId as Id;
        use RowKind::{Button, Danger, Primary};
        let region = || choice(Id::Region, "Región", format::region(self.region));
        let close = |label: &str| row(Id::Close, Button, label);
        // Said before the page opens, because it covers everything.
        let private = "Se abrirá la página de Battle.net. Toca un campo y pulsa Steam + X para \
                       escribir. AFK nunca ve tu contraseña."
            .to_string();
        let (title, body, warning, rows) = match account {
            Account::SignedOut => (
                "Iniciar sesión",
                private,
                String::new(),
                vec![
                    region(),
                    row(Id::SignIn, Primary, "Iniciar sesión en Battle.net"),
                    close("Ahora no"),
                ],
            ),
            Account::SigningIn => (
                "Iniciando sesión…",
                "Toca un campo de la página de Battle.net y abre el teclado con Steam + X. \
                 La ventana se cerrará sola al terminar."
                    .into(),
                String::new(),
                vec![
                    close("Ocultar"),
                    row(Id::AbortSignIn, Danger, "Cancelar el inicio"),
                ],
            ),
            Account::SignedIn { name, region } => (
                "Tu cuenta",
                format!(
                    "{}\nRegión: {}",
                    name.as_deref().unwrap_or("Sesión iniciada"),
                    format::region(*region)
                ),
                String::new(),
                vec![row(Id::SignOut, Danger, "Cerrar sesión"), close("Cerrar")],
            ),
            Account::Expired => (
                "Tu sesión ha caducado",
                private,
                "Inicia sesión de nuevo para jugar.".into(),
                vec![
                    region(),
                    row(Id::SignIn, Primary, "Volver a iniciar sesión"),
                    close("Ahora no"),
                ],
            ),
            Account::Failed(message) => (
                "No se pudo iniciar sesión",
                private,
                message.clone(),
                vec![
                    region(),
                    row(Id::SignIn, Primary, "Reintentar"),
                    close("Cerrar"),
                ],
            ),
        };
        PanelView {
            title: title.into(),
            body,
            warning,
            rows,
            ..PanelView::default()
        }
    }
}

/// What A does on a game's card.
#[derive(Debug, PartialEq, Eq)]
pub enum Primary {
    Send(Command),
    Open(Panel),
    Nothing,
}

pub fn primary(game: &Game, account: &Account) -> Primary {
    let id = game.id.clone();
    match &game.state {
        State::Unavailable => Primary::Nothing,
        State::NotInstalled => Primary::Open(Panel::Install(id)),
        State::Working(_) => Primary::Open(Panel::GameMenu(id)),
        State::Paused(_) => Primary::Send(Command::Resume(id)),
        State::UpdateAvailable { .. } => Primary::Send(Command::Update(id)),
        State::Ready if matches!(account, Account::SignedIn { .. }) => {
            Primary::Send(Command::Play(id))
        }
        State::Ready => Primary::Open(Panel::Account),
        State::Launching | State::Running => Primary::Nothing,
        State::Failed { retry, .. } => Primary::Send(retry.clone()),
    }
}

/// The name of that action, for the legend of buttons.
pub fn primary_label(game: &Game, account: &Account) -> &'static str {
    match &game.state {
        State::Unavailable => "",
        State::NotInstalled => "Instalar",
        State::Working(_) => "Pausar o cancelar",
        State::Paused(_) => "Reanudar",
        State::UpdateAvailable { .. } => "Actualizar",
        State::Ready if matches!(account, Account::SignedIn { .. }) => "Jugar",
        State::Ready => "Iniciar sesión",
        State::Launching | State::Running => "",
        State::Failed { .. } => "Reintentar",
    }
}

const GET_PROTON: &str = "En Steam, busca «Proton Experimental» en tu biblioteca e instálalo.";

/// What AFK needs from the console, and whether it is there.
fn checks(s: &Snapshot) -> Vec<Notice> {
    let check = |good: bool, title: &str, text: String| Notice {
        title: title.into(),
        text,
        tone: if good { Tone::Good } else { Tone::Bad },
    };
    // Those that can be installed; the rest know nothing of Proton.
    let games = || s.games.iter().filter(|g| g.state != State::Unavailable);
    let proton = games().find_map(|g| g.protons.first());
    let needed = games().map(|g| g.size).min().unwrap_or(0);
    let roomiest = s.locations.iter().max_by_key(|l| l.free);
    vec![
        match proton {
            Some(name) => check(true, "Proton", format!("Se usará {name}.")),
            None => check(false, "Falta Proton", GET_PROTON.into()),
        },
        match s.browser {
            true => check(true, "Navegador", "Listo para iniciar sesión.".into()),
            false => check(
                false,
                "Falta Chromium",
                "Sirve para iniciar sesión. Instálalo desde Discover, en Modo Escritorio.".into(),
            ),
        },
        match roomiest {
            Some(l) if l.free >= needed => check(
                true,
                "Espacio",
                format!("{} libres en «{}».", format::bytes(l.free), l.name),
            ),
            _ => check(
                false,
                "Falta espacio",
                format!(
                    "Hacen falta {} y quedan {}.",
                    format::bytes(needed),
                    format::bytes(roomiest.map_or(0, |l| l.free))
                ),
            ),
        },
    ]
}

/// The user's games: installed, or on their way.
pub fn on_shelf(game: &Game) -> bool {
    !matches!(game.state, State::Unavailable | State::NotInstalled)
}

/// Where a direction leads among rows of cards.
fn step(rows: &[Vec<String>], (r, c): (usize, usize), input: Input) -> (usize, usize) {
    let row = match input {
        Input::Up => r.saturating_sub(1),
        Input::Down => (r + 1).min(rows.len() - 1),
        _ => r,
    };
    let column = match input {
        Input::Left => c.saturating_sub(1),
        Input::Right => c + 1,
        _ => c,
    };
    (row, column.min(rows[row].len() - 1))
}

/// Finds a card again, or the nearest to where it was.
fn settle(rows: &[Vec<String>], card: &mut String, position: &mut (usize, usize)) {
    if let Some(found) = find(rows, card) {
        *position = found;
    } else if let Some(last) = rows.len().checked_sub(1) {
        let r = position.0.min(last);
        let c = position.1.min(rows[r].len() - 1);
        *position = (r, c);
        card.clone_from(&rows[r][c]);
    } else {
        *position = (0, 0);
        card.clear();
    }
}

fn game<'a>(s: &'a Snapshot, id: &str) -> Option<&'a Game> {
    s.games.iter().find(|g| g.id == id)
}

fn find(shelf: &[Vec<String>], tile: &str) -> Option<(usize, usize)> {
    shelf
        .iter()
        .enumerate()
        .find_map(|(r, row)| row.iter().position(|t| t == tile).map(|c| (r, c)))
}

/// A panel closes by itself when what it was about is gone.
fn applies(panel: &Panel, s: &Snapshot) -> bool {
    match panel {
        Panel::GameMenu(id) => game(s, id).is_some(),
        Panel::Install(id) => game(s, id).is_some_and(|g| g.state == State::NotInstalled),
        Panel::ConfirmCancel(id) => game(s, id).is_some_and(|g| {
            matches!(
                g.state,
                State::Working(_) | State::Paused(_) | State::Failed { .. }
            )
        }),
        Panel::ConfirmSignOut => matches!(s.account, Account::SignedIn { .. }),
        Panel::Setup(_)
        | Panel::System
        | Panel::Notices
        | Panel::Account
        | Panel::Settings
        | Panel::Upgrade
        | Panel::About => true,
    }
}

/// The row that keeps focus: the same one if it is still there, otherwise the
/// nearest one that can take it.
fn focused(rows: &[Row], id: RowId, index: usize) -> usize {
    if let Some(i) = rows.iter().position(|r| r.id == id && r.enabled) {
        return i;
    }
    rows.iter()
        .enumerate()
        .filter(|(_, r)| r.enabled)
        .min_by_key(|(i, _)| i.abs_diff(index))
        .map_or(0, |(i, _)| i)
}

#[cfg(test)]
#[path = "nav_tests.rs"]
mod tests;
