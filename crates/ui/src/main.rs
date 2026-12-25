//! AFK's interface. It draws what the engine reports and sends it commands;
//! see `afk_api`.

mod art;
mod background;
mod catalog;
mod demo;
mod format;
mod input;
mod nav;
mod notices;
mod pictures;
mod prefs;
mod screen;

use std::cell::RefCell;
use std::path::PathBuf;
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use afk_api::{Account, Backend, Command, Snapshot, State, Upgrade};
use afk_launcher::{backend::Engine, place::Place, upgrade};
use slint::winit_030::{winit::event::WindowEvent, EventResult, WinitWindowAccessor};
use slint::ComponentHandle;

use crate::background::Background;
use crate::nav::{Effect, Input, Nav, Panel, Step, Top};

slint::include_modules!();

const HELP: &str = "\
afk-ui — interfaz de AFK

  --demo                  motor de demostración: sin red ni disco
  --state ESTADO          not-installed, working, paused, update, ready,
                          launching, running o error
  --account CUENTA        signed-out, signing-in, signed-in, expired o failed
  --games N               de 1 a 6 juegos en la demostración
  --freeze                la demostración no avanza
  --open PANTALLA         home, catalog, welcome, checks, connect, system,
                          notices, options, install, account, sign-out,
                          settings, upgrade o about
  --press up,down,...     pulsa botones al arrancar: up, down, left, right,
                          accept, back, menu y system
  --reduce-motion         sin animaciones
  --background FONDO      ember, ember-gold, obsidian-ribbons, obsidian-ribs,
                          shelter-shadow, shelter-columns, stillness-dunes,
                          stillness-water, rings o game
  --splash MS             con --screenshot, ese instante de la presentación
  --windowed              en una ventana, no a pantalla completa
  --screenshot FICHERO    guarda una imagen PNG y sale
  --size ANCHOxALTO       tamaño para --screenshot (1280x800)
  --fetch-catalog         descarga de Blizzard las imágenes de sus juegos y sale
  --catalog DIR           usa ese catálogo en vez del descargado
  --export-art CARPETA    dibuja las imágenes para la biblioteca de Steam y sale
  --version               dice la versión y sale
";

#[derive(Default)]
struct Args {
    demo: bool,
    options: demo::Options,
    open: Option<String>,
    press: Vec<Input>,
    reduce_motion: bool,
    background: Option<Background>,
    windowed: bool,
    screenshot: Option<PathBuf>,
    splash: Option<u16>,
    size: Option<(u32, u32)>,
    export_art: Option<PathBuf>,
    fetch_catalog: bool,
    catalog: Option<PathBuf>,
    version: bool,
}

fn parse(args: impl Iterator<Item = String>) -> Result<Args, String> {
    let mut a = Args {
        // There is no system convention for this on SteamOS.
        reduce_motion: std::env::var_os("AFK_REDUCED_MOTION").is_some_and(|v| v != "0"),
        ..Args::default()
    };
    let mut args = args.peekable();
    while let Some(name) = args.next() {
        let mut value = || args.next().ok_or(format!("{name} necesita un valor"));
        match name.as_str() {
            "--demo" => a.demo = true,
            "--freeze" => a.options.freeze = true,
            "--reduce-motion" => a.reduce_motion = true,
            "--windowed" => a.windowed = true,
            "--background" => {
                let v = value()?;
                a.background =
                    Some(Background::parse(&v).ok_or(format!("fondo desconocido: {v}"))?);
            }
            "--state" => {
                let v = value()?;
                a.options.state =
                    demo::DemoState::parse(&v).ok_or(format!("estado desconocido: {v}"))?;
            }
            "--account" => {
                let v = value()?;
                if !demo::ACCOUNTS.contains(&v.as_str()) {
                    return Err(format!("cuenta desconocida: {v}"));
                }
                a.options.account = Some(v);
            }
            "--games" => {
                a.options.games = value()?
                    .parse()
                    .ok()
                    .filter(|n| (1..=6).contains(n))
                    .ok_or("--games va de 1 a 6")?;
            }
            "--open" => a.open = Some(value()?),
            "--press" => {
                a.press = value()?
                    .split(',')
                    .map(|v| input_named(v).ok_or(format!("botón desconocido: {v}")))
                    .collect::<Result<_, _>>()?;
            }
            "--screenshot" => a.screenshot = Some(value()?.into()),
            "--splash" => {
                a.splash = Some(
                    value()?
                        .parse()
                        .map_err(|_| "--splash va en milisegundos")?,
                );
            }
            "--export-art" => a.export_art = Some(value()?.into()),
            "--fetch-catalog" => a.fetch_catalog = true,
            "--catalog" => a.catalog = Some(value()?.into()),
            "--size" => {
                let v = value()?;
                let size = v
                    .split_once('x')
                    .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)));
                a.size = Some(size.ok_or(format!("tamaño no válido: {v}"))?);
            }
            "--version" => a.version = true,
            "-h" | "--help" => return Err(String::new()),
            other => return Err(format!("opción desconocida: {other}")),
        }
    }
    Ok(a)
}

/// The splash stays on its last picture while there is something to load, but no
/// longer than this: first for the network, then for anything.
const NETWORK: Duration = Duration::from_secs(5);
const ANYTHING: Duration = Duration::from_secs(10);
/// A wait shorter than this is not worth a word.
const UNNOTICED: Duration = Duration::from_millis(400);

struct App {
    ui: slint::Weak<AppWindow>,
    backend: Arc<dyn Backend>,
    snapshot: Snapshot,
    nav: Nav,
    screen: screen::Screen,
    gate: Option<input::Gate>,
    focused: bool,
    active: bool,
    /// No animations, whatever the preference, to take a picture.
    still: bool,
    /// The catalogue's pictures, which may be on their way.
    shelf: catalog::Shared,
    /// Since when the splash waits.
    waiting: Option<Instant>,
    /// The user wants in: the network can go on without them.
    hurried: bool,
    /// AFK opens again after closing.
    restart: bool,
    /// Nothing is written in the demo.
    keep_preferences: bool,
}

/// What is worth drawing even at rest.
fn outline(s: &Snapshot) -> impl PartialEq + '_ {
    let games: Vec<_> = s
        .games
        .iter()
        .map(|g| (&g.id, std::mem::discriminant(&g.state)))
        .collect();
    (games, &s.account, std::mem::discriminant(&s.upgrade))
}

fn playing(s: &Snapshot) -> bool {
    s.games
        .iter()
        .any(|g| matches!(g.state, State::Launching | State::Running))
}

/// The game reads the same controller and needs the battery more than we do.
fn resting(focused: bool, s: &Snapshot) -> bool {
    !focused || playing(s)
}

impl App {
    fn show(&mut self) {
        if let Some(ui) = self.ui.upgrade() {
            self.screen.show(&ui, &self.nav, &self.snapshot);
            let now = chrono::Local::now().format("%H:%M").to_string();
            ui.set_clock(now.into());
        }
    }

    fn refresh(&mut self) {
        let next = self.backend.snapshot();
        let turned = outline(&next) != outline(&self.snapshot);
        // The game was in front of us. Its end may not bring the focus event
        // that would make the controller work again.
        if playing(&self.snapshot) && !playing(&next) {
            self.focused = true;
        }
        // Nor may the end of the sign-in browser.
        if self.snapshot.account == Account::SigningIn && next.account != Account::SigningIn {
            self.focused = true;
        }
        let arrived = self.screen.collect();
        self.snapshot = next;
        self.nav.sync(&self.snapshot);
        if self.nav.auto_upgrade
            && matches!(self.snapshot.upgrade, Upgrade::Available { .. })
            && !playing(&self.snapshot)
        {
            self.backend.send(Command::Upgrade);
        }

        let active = !resting(self.focused, &self.snapshot);
        if active != self.active {
            self.active = active;
            if let Some(gate) = &self.gate {
                gate.set(active);
            }
        }
        // At rest only a change of state is drawn: not the progress of a
        // download, nor the passing minutes.
        if turned || active || arrived {
            self.show();
        }
    }

    /// Ends the splash once what it hides is ready.
    fn open_up(&mut self) {
        let Some(ui) = self.ui.upgrade().filter(|ui| ui.get_splash_waiting()) else {
            return;
        };
        let waited = self.waiting.get_or_insert_with(Instant::now).elapsed();
        let (cards, progress) = {
            let shelf = self.shelf.lock().unwrap();
            (shelf.settled(), shelf.progress())
        };
        let network = cards || self.hurried || waited > NETWORK;
        if network && self.screen.settled() || waited > ANYTHING {
            ui.invoke_enter_splash();
        } else if waited > UNNOTICED {
            ui.set_splash_note("Preparando el catálogo…".into());
            ui.set_splash_progress(progress);
        }
    }

    fn run(&mut self, effects: Vec<Effect>) {
        for effect in effects {
            match effect {
                Effect::Send(command) => self.backend.send(command),
                Effect::Quit => {
                    let _ = slint::quit_event_loop();
                }
                Effect::Restart => {
                    self.restart = true;
                    let _ = slint::quit_event_loop();
                }
                Effect::SavePreferences if self.keep_preferences => prefs::Preferences {
                    reduce_motion: self.nav.reduce_motion,
                    region: self.nav.region,
                    background: self.nav.background,
                    welcomed: self.nav.welcomed,
                    auto_upgrade: self.nav.auto_upgrade,
                }
                .save(),
                Effect::SavePreferences => {}
            }
        }
        if let Some(ui) = self.ui.upgrade() {
            let ms = if self.nav.reduce_motion || self.still {
                0
            } else {
                260
            };
            ui.set_motion(ms);
        }
        self.refresh();
        self.show();
    }

    fn input(&mut self, input: Input) {
        let effects = self.nav.input(input, &self.snapshot);
        self.run(effects);
    }
}

fn input_named(name: &str) -> Option<Input> {
    match name {
        "up" => Some(Input::Up),
        "down" => Some(Input::Down),
        "left" => Some(Input::Left),
        "right" => Some(Input::Right),
        "accept" => Some(Input::Accept),
        "back" => Some(Input::Back),
        "menu" => Some(Input::Menu),
        "system" => Some(Input::System),
        _ => None,
    }
}

fn open_panel(nav: &mut Nav, name: &str, s: &Snapshot) -> Result<(), String> {
    let game = s.games.first().map_or(String::new(), |g| g.id.clone());
    let panel = match name {
        "home" => return Ok(()),
        "catalog" => {
            nav.open_catalog(s);
            return Ok(());
        }
        "welcome" => Panel::Setup(Step::Welcome),
        "checks" => Panel::Setup(Step::Checks),
        "connect" => Panel::Setup(Step::Connect),
        "system" => Panel::System,
        "notices" => Panel::Notices,
        "options" => Panel::GameMenu(game),
        "install" => Panel::Install(game),
        "account" => Panel::Account,
        "sign-out" => Panel::ConfirmSignOut,
        "settings" => Panel::Settings,
        "upgrade" => Panel::Upgrade,
        "about" => Panel::About,
        _ => return Err(format!("panel desconocido: {name}")),
    };
    nav.open(panel, s);
    nav.sync(s);
    Ok(())
}

/// Shows the window until it closes. `true` when AFK must open again.
fn start(
    args: Args,
    backend: Arc<dyn Backend>,
    shelf: catalog::Shared,
) -> Result<bool, Box<dyn std::error::Error>> {
    let ui = AppWindow::new()?;
    let preferences = if args.demo {
        prefs::Preferences::default()
    } else {
        prefs::Preferences::load()
    };
    let snapshot = backend.snapshot();
    let mut nav = Nav::new(&snapshot);
    nav.region = preferences.region;
    nav.background = args.background.unwrap_or(preferences.background);
    nav.welcomed = preferences.welcomed;
    nav.auto_upgrade = preferences.auto_upgrade;
    nav.reduce_motion = preferences.reduce_motion || args.reduce_motion;
    if let Some(panel) = &args.open {
        open_panel(&mut nav, panel, &snapshot)?;
    } else if nav.is_new(&snapshot) {
        nav.setup(Step::Welcome, &snapshot);
    }
    // Art is already in place in the first frame, without fading in.
    let still = nav.reduce_motion || args.screenshot.is_some();
    ui.set_motion(if still { 0 } else { 260 });
    ui.set_demo(args.demo);

    let screen = screen::Screen::new(&ui);
    let app = Rc::new(RefCell::new(App {
        ui: ui.as_weak(),
        backend,
        snapshot,
        nav,
        screen,
        gate: None,
        focused: true,
        active: true,
        still: args.screenshot.is_some(),
        shelf,
        waiting: None,
        hurried: false,
        restart: false,
        keep_preferences: !args.demo,
    }));
    app.borrow_mut().show();
    for &pressed in &args.press {
        app.borrow_mut().input(pressed);
    }

    // Callbacks from the window.
    ui.on_tile_tapped({
        let app = app.clone();
        move |row, column| {
            let app = &mut *app.borrow_mut();
            let effects = app
                .nav
                .tap_tile(row as usize, column as usize, &app.snapshot);
            app.run(effects);
        }
    });
    ui.on_pick_tapped({
        let app = app.clone();
        move |row, column| {
            let app = &mut *app.borrow_mut();
            let effects = app
                .nav
                .tap_pick(row as usize, column as usize, &app.snapshot);
            app.run(effects);
        }
    });
    let hurry = {
        let app = app.clone();
        let weak = ui.as_weak();
        move || {
            if let Some(ui) = weak.upgrade() {
                app.borrow_mut().hurried = true;
                ui.invoke_skip_splash();
            }
        }
    };
    ui.on_splash_tapped(hurry.clone());
    ui.on_row_tapped({
        let app = app.clone();
        move |index| {
            let app = &mut *app.borrow_mut();
            let effects = app.nav.tap_row(index as usize, &app.snapshot);
            app.run(effects);
        }
    });
    ui.on_top_tapped({
        let app = app.clone();
        move |index| {
            let app = &mut *app.borrow_mut();
            let top = match index {
                0 => Top::System,
                1 => Top::Notices,
                _ => Top::Account,
            };
            app.nav.tap_top(top, &app.snapshot);
            app.show();
        }
    });
    let key = {
        let app = app.clone();
        let weak = ui.as_weak();
        move |name: slint::SharedString| {
            // During the splash a button only hurries it.
            if weak.upgrade().is_some_and(|ui| ui.get_splash_playing()) {
                hurry();
                return;
            }
            if let Some(input) = input_named(&name) {
                app.borrow_mut().input(input);
            }
        }
    };
    ui.on_key(key.clone());
    ui.on_hint_tapped(key);

    let timer = slint::Timer::default();
    if let Some(path) = args.screenshot.clone() {
        let weak = ui.as_weak();
        if let Some(at) = args.splash {
            ui.set_splash_at(at.into());
        }
        let (width, height) = args.size.unwrap_or((1280, 800));
        ui.window()
            .set_size(slint::PhysicalSize::new(width, height));
        // The size decides which background it takes.
        {
            let app = &mut *app.borrow_mut();
            app.show();
            app.screen.finish();
            app.show();
        }
        // Time for the window to take its size and draw.
        timer.start(
            slint::TimerMode::SingleShot,
            Duration::from_millis(900),
            move || {
                if let Some(ui) = weak.upgrade() {
                    if let Err(e) = save_snapshot(&ui, &path) {
                        eprintln!("afk-ui: {e}");
                    }
                }
                let _ = slint::quit_event_loop();
            },
        );
    } else {
        if !args.windowed && !cfg!(target_os = "macos") {
            ui.window().set_fullscreen(true);
        }
        if !still {
            play_splash(&ui);
        }
        // Keyboard and touch arrive by themselves; the controller does not.
        let weak = ui.as_weak();
        let gate = input::start(move |input| {
            let weak = weak.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = weak.upgrade() {
                    let name = match input {
                        Input::Up => "up",
                        Input::Down => "down",
                        Input::Left => "left",
                        Input::Right => "right",
                        Input::Accept => "accept",
                        Input::Back => "back",
                        Input::Menu => "menu",
                        Input::System => "system",
                    };
                    ui.invoke_key(name.into());
                }
            });
        });
        app.borrow_mut().gate = Some(gate);

        let watched = app.clone();
        ui.window().on_winit_window_event(move |_, event| {
            if let WindowEvent::Focused(focused) = event {
                let app = watched.clone();
                let focused = *focused;
                // Outside the event handler, which may run while the app is borrowed.
                slint::Timer::single_shot(Duration::ZERO, move || {
                    let mut app = app.borrow_mut();
                    app.focused = focused;
                    app.refresh();
                });
            }
            EventResult::Propagate
        });

        // Ten times a second in use; once a second at rest, to see the game close.
        let app = app.clone();
        let mut skipped = 0;
        timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(100),
            move || {
                let mut app = app.borrow_mut();
                skipped += 1;
                if app.active || skipped >= 10 {
                    skipped = 0;
                    app.refresh();
                }
                app.open_up();
            },
        );
    }

    ui.run()?;
    let restart = app.borrow().restart;
    Ok(restart)
}

/// Plays the splash from the first frame on screen: the time spent opening the
/// window and loading its images would otherwise eat its beginning.
fn play_splash(ui: &AppWindow) {
    ui.invoke_prepare_splash();
    let weak = ui.as_weak();
    let mut waiting = true;
    let notified = ui.window().set_rendering_notifier(move |state, _| {
        if waiting && matches!(state, slint::RenderingState::AfterRendering) {
            waiting = false;
            let weak = weak.clone();
            slint::Timer::single_shot(Duration::ZERO, move || {
                if let Some(ui) = weak.upgrade() {
                    ui.invoke_play_splash();
                }
            });
        }
    });
    if notified.is_err() {
        ui.invoke_play_splash();
    }
}

fn save_snapshot(ui: &AppWindow, path: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    let pixels = ui.window().take_snapshot()?;
    image::save_buffer(
        path,
        pixels.as_bytes(),
        pixels.width(),
        pixels.height(),
        image::ExtendedColorType::Rgba8,
    )?;
    Ok(())
}

/// Becomes the program at `path`, with the same options. Steam goes on seeing
/// the same process. Returns only if it cannot.
fn reopen(path: &std::path::Path) -> ExitCode {
    use std::os::unix::process::CommandExt;
    let error = std::process::Command::new(path)
        .args(std::env::args_os().skip(1))
        .exec();
    eprintln!("afk-ui: no puedo volver a abrir AFK: {error}");
    ExitCode::FAILURE
}

fn main() -> ExitCode {
    // Asked now: once replaced by a new version, the answer would be another.
    let program = std::env::current_exe();
    let args = match parse(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(message) => {
            eprintln!("{message}\n{HELP}");
            return ExitCode::from(2);
        }
    };
    if args.version {
        println!("afk-ui {}", upgrade::VERSION);
        return ExitCode::SUCCESS;
    }
    if let Some(folder) = &args.export_art {
        return match art::export(folder) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("afk-ui: {e}");
                ExitCode::FAILURE
            }
        };
    }
    // A demo shows a catalogue only when asked, to be the same everywhere.
    let catalogue = args.catalog.clone().or_else(catalog::folder);
    if args.fetch_catalog {
        let fetched = catalogue
            .ok_or_else(|| "no sé dónde guardar el catálogo".to_string())
            .and_then(|to| catalog::fetch(&to, &Default::default()).map(|whole| (whole, to)));
        return match fetched {
            Ok((true, to)) => {
                println!("Catálogo completo en {}", to.display());
                ExitCode::SUCCESS
            }
            Ok((false, _)) => {
                eprintln!("afk-ui: faltan imágenes. Repítelo para descargar solo esas");
                ExitCode::FAILURE
            }
            Err(e) => {
                eprintln!("afk-ui: {e}");
                ExitCode::FAILURE
            }
        };
    }
    if args.screenshot.is_some() {
        // Exact pixels, whatever the screen's density. Set before any thread.
        std::env::set_var("SLINT_SCALE_FACTOR", "1");
    }

    let mut engine = None;
    let backend: Arc<dyn Backend> = if args.demo {
        Arc::new(demo::Demo::new(args.options.clone()))
    } else {
        match Place::find() {
            Ok(place) => {
                if args.screenshot.is_none() {
                    match (upgrade::apply(&place), &program) {
                        (Ok(true), Ok(program)) => return reopen(program),
                        (Err(e), _) => eprintln!("afk-ui: {e}"),
                        _ => {}
                    }
                }
                engine.insert(Arc::new(Engine::new(place))).clone()
            }
            Err(e) => {
                eprintln!("afk-ui: {e}");
                return ExitCode::FAILURE;
            }
        }
    };

    // A screenshot shows what is there, without waiting for the network.
    let shown = catalogue.filter(|_| !args.demo || args.catalog.is_some());
    let catalogued = catalog::Catalogued::new(backend, shown.as_deref());
    if let Some(folder) = shown.filter(|_| args.screenshot.is_none()) {
        catalogued.fill(folder, catalog::fetch);
    }
    let shelf = catalogued.shelf();
    let backend: Arc<dyn Backend> = Arc::new(catalogued);

    let result = start(args, backend, shelf);
    if let Some(engine) = engine {
        engine.close();
    }
    match (result, program) {
        (Ok(true), Ok(program)) => reopen(&program),
        (Ok(_), _) => ExitCode::SUCCESS,
        (Err(e), _) => {
            eprintln!("afk-ui: {e}");
            ExitCode::FAILURE
        }
    }
}
