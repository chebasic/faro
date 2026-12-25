//! The engine as the interface sees it. Commands return at once: the work
//! runs in its own thread and leaves its state in the snapshot.

use crate::login::{self, Browser};
use crate::place::{message, Place};
use crate::play::{play, Step};
use crate::session::Info;
use crate::steam::{executable, Steam};
use crate::upgrade::{self, Release, Source};
use afk_api::{Account, Artwork, Backend, Command, Game, Phase, Progress, Region, Snapshot, State, Upgrade};
use afk_engine::{Choice, Error, Installation, Pause, Server, Status, Work, PRODUCT};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// What the game takes, from Blizzard's lists for version 1.60.1.
const SIZE: u64 = 51_000_000_000;
const SIZE_HIGH_RES: u64 = 91_000_000_000;
/// How often to look at the disks and at the session.
const LOOK: Duration = Duration::from_secs(5);
/// How often to ask for updates, and how soon after a failure.
const CHECK: Duration = Duration::from_secs(3600);
const CHECK_AGAIN: Duration = Duration::from_secs(300);
/// The same for AFK itself.
const CHECK_UPGRADE: Duration = Duration::from_secs(6 * 3600);
/// A game that fails sooner than this never really opened.
const TOO_SOON: u64 = 20;
const NO_BROWSER: &str = "Para iniciar sesión hace falta Chromium. En Modo Escritorio, instálalo desde Discover y vuelve a intentarlo.";

pub struct Engine(Arc<Shared>);

struct Shared {
    place: Place,
    server: Server,
    source: Source,
    inner: Mutex<Inner>,
    closing: Condvar,
    browser: fn(&Path) -> Option<Browser>,
    /// Where to sign in. Replaced in tests.
    login_url: fn(afk_ticket::Region) -> String,
    /// Held while the browser is open: two would share a profile.
    browsing: Mutex<()>,
}

struct Inner {
    snapshot: Snapshot,
    /// The session behind `snapshot.account`.
    session: Option<Info>,
    /// Stops the work under way.
    pause: Pause,
    cancelled: bool,
    /// Set to abandon the sign-in under way.
    signing: Option<Arc<AtomicBool>>,
    /// The folder of the game is not there, perhaps for want of its card.
    missing: bool,
    /// When to ask for updates next.
    check: Instant,
    /// The new version of AFK behind `snapshot.upgrade`.
    release: Option<Release>,
    /// When to ask for a new version of AFK next.
    check_upgrade: Instant,
    closed: bool,
    threads: Vec<JoinHandle<()>>,
}

impl Engine {
    pub fn new(place: Place) -> Self {
        Self::with(place, Server::default(), Source::default(), Browser::find)
    }

    fn with(place: Place, server: Server, source: Source, browser: fn(&Path) -> Option<Browser>) -> Self {
        let session = place.sessions().info();
        let game = Game {
            id: PRODUCT.into(),
            title: "WoW: Forever".into(),
            description: "World of Warcraft: Forever, de Blizzard Entertainment.".into(),
            artwork: Artwork::default(),
            installed_version: None,
            state: State::NotInstalled,
            size: SIZE,
            size_high_res: Some(SIZE_HIGH_RES),
            protons: protons(&place),
            proton: place.proton(PRODUCT),
        };
        let snapshot = Snapshot {
            account: account(session),
            games: vec![game],
            locations: place.locations(),
            browser: browser(&place.home).is_some(),
            upgrade: match upgrade::ready(&place) {
                _ if !upgrade::supported(&place) => Upgrade::Unsupported,
                Some(version) => Upgrade::Ready { version },
                None => Upgrade::Unknown,
            },
        };
        let inner = Inner {
            snapshot,
            session,
            pause: Pause::default(),
            cancelled: false,
            signing: None,
            missing: false,
            check: Instant::now(),
            release: None,
            check_upgrade: Instant::now(),
            closed: false,
            threads: Vec::new(),
        };
        let shared = Arc::new(Shared {
            place,
            server,
            source,
            inner: Mutex::new(inner),
            closing: Condvar::new(),
            browser,
            login_url: afk_ticket::Region::login_url,
            browsing: Mutex::new(()),
        });
        shared.settle(&mut shared.lock());
        // Not awaited at the end: it only looks, and may be waiting for the network.
        let watcher = shared.clone();
        thread::spawn(move || watcher.watch());
        Self(shared)
    }

    /// Waits for everything to end well: a download is paused, and a game that
    /// is open is waited for, to remove the session from Wine afterwards.
    pub fn close(&self) {
        let threads = {
            let mut inner = self.0.lock();
            inner.closed = true;
            inner.pause.stop();
            inner.abandon_sign_in();
            std::mem::take(&mut inner.threads)
        };
        self.0.closing.notify_all();
        for thread in threads {
            let _ = thread.join();
        }
    }
}

impl Backend for Engine {
    fn snapshot(&self) -> Snapshot {
        self.0.lock().snapshot.clone()
    }

    fn send(&self, command: Command) {
        let mut inner = self.0.lock();
        if inner.closed {
            return;
        }
        let state = inner.state().clone();
        let failed = matches!(state, State::Failed { .. });
        let updatable = matches!(state, State::UpdateAvailable { .. });
        match &command {
            Command::SignIn(region) if inner.signing.is_none() => {
                let region = match region {
                    Region::Eu => afk_ticket::Region::Eu,
                    Region::Us => afk_ticket::Region::Us,
                    Region::Kr => afk_ticket::Region::Kr,
                };
                let stop = Arc::new(AtomicBool::new(false));
                inner.signing = Some(stop.clone());
                inner.snapshot.account = Account::SigningIn;
                self.0.spawn(&mut inner, move |shared| shared.sign_in(region, &stop));
            }
            // While signing in, this only abandons it: the kept session stays.
            Command::SignOut if inner.signing.is_some() => {
                inner.abandon_sign_in();
                inner.snapshot.account = account(inner.session);
            }
            Command::SignOut => self.0.spawn(&mut inner, Shared::sign_out),
            Command::Install { game, folder, region, language, high_res } => {
                if game != PRODUCT || !(state == State::NotInstalled || failed) {
                    return;
                }
                let folder = Place::inside(folder);
                if let Err(message) = self.0.place.remember_game(&folder) {
                    *inner.state() = State::Failed { message, retry: command };
                    return;
                }
                let region = match region {
                    Region::Eu => "eu",
                    Region::Us => "us",
                    Region::Kr => "kr",
                };
                let choice = Choice { region: region.into(), language: language.clone(), high_res: *high_res };
                self.0.work(&mut inner, Work::Install(choice), command);
            }
            Command::Update(game) if game == PRODUCT && (updatable || failed) => {
                self.0.work(&mut inner, Work::Update, command);
            }
            Command::Verify(game) if game == PRODUCT && (updatable || failed || state == State::Ready) => {
                self.0.work(&mut inner, Work::Verify, command);
            }
            Command::Resume(game) if game == PRODUCT && (failed || matches!(state, State::Paused(_))) => {
                self.0.work(&mut inner, Work::Resume, command);
            }
            Command::Pause(game) if game == PRODUCT && matches!(state, State::Working(_)) => inner.pause.stop(),
            Command::Cancel(game) if game == PRODUCT => match state {
                State::Working(_) => {
                    inner.cancelled = true;
                    inner.pause.stop();
                }
                State::Paused(_) | State::Failed { .. } => {
                    // Nothing else may start in the meantime.
                    *inner.state() = State::Working(progress(Phase::Finishing));
                    self.0.spawn(&mut inner, |shared| shared.cancel());
                }
                _ => {}
            },
            Command::Play(game) if game == PRODUCT && (failed || state == State::Ready) => {
                *inner.state() = State::Launching;
                self.0.spawn(&mut inner, Shared::play);
            }
            // On failure the interface goes on showing the one in use.
            Command::SetProton { game, proton } if game == PRODUCT => {
                match self.0.place.remember_proton(PRODUCT, proton.as_deref()) {
                    Ok(()) => inner.snapshot.games[0].proton = proton.clone(),
                    Err(message) => eprintln!("afk: {message}"),
                }
            }
            Command::CheckUpgrade if inner.can_check_upgrade() => {
                inner.snapshot.upgrade = Upgrade::Checking;
                self.0.check_upgrade(&mut inner, true);
            }
            Command::Upgrade => self.0.upgrade(&mut inner),
            _ => {}
        }
    }
}

impl Inner {
    fn can_check_upgrade(&self) -> bool {
        use Upgrade::{Available, Current, Failed, Unknown};
        matches!(self.snapshot.upgrade, Unknown | Current | Available { .. } | Failed(_))
    }

    /// There is only one game for now.
    fn state(&mut self) -> &mut State {
        &mut self.snapshot.games[0].state
    }

    fn abandon_sign_in(&mut self) {
        if let Some(stop) = self.signing.take() {
            stop.store(true, Ordering::Relaxed);
        }
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn installation(&self) -> Installation {
        Installation::new(self.place.game())
    }

    fn spawn(self: &Arc<Self>, inner: &mut Inner, act: impl FnOnce(&Self) + Send + 'static) {
        let shared = self.clone();
        inner.threads.retain(|thread| !thread.is_finished());
        inner.threads.push(thread::spawn(move || act(&shared)));
    }

    /// Shows what is on the disk while nothing is under way.
    fn settle(&self, inner: &mut Inner) {
        let folder = self.place.game();
        inner.missing = self.place.chosen_game().is_some() && !folder.join(".faro").is_dir();
        let retry = |command: fn(String) -> Command| command(PRODUCT.into());
        let (state, version) = if inner.missing {
            let message = format!("No encuentro el juego en {}. Si está en una microSD, comprueba que está puesta.", folder.display());
            (State::Failed { message, retry: retry(Command::Resume) }, None)
        } else {
            match self.installation().status() {
                Ok(Status::NotInstalled) => (State::NotInstalled, None),
                Ok(Status::Unfinished(_)) => (State::Paused(progress(Phase::Preparing)), None),
                Ok(Status::Installed(installed)) => (State::Ready, Some(installed.version)),
                Err(error) => (State::Failed { message: message(error), retry: retry(Command::Verify) }, None),
            }
        };
        *inner.state() = state;
        inner.snapshot.games[0].installed_version = version;
    }

    /// Installs, updates, repairs or resumes. `command` is what to repeat if
    /// it fails before anything is on the disk.
    fn work(self: &Arc<Self>, inner: &mut Inner, work: Work, command: Command) {
        *inner.state() = State::Working(progress(Phase::Preparing));
        inner.pause = Pause::default();
        inner.cancelled = false;
        let pause = inner.pause.clone();
        self.spawn(inner, move |shared| {
            let installation = shared.installation();
            if work == Work::Resume && !matches!(installation.status(), Ok(Status::Unfinished(_))) {
                // The card is still out, or it came back with the game whole.
                return shared.settle(&mut shared.lock());
            }
            let mut last = progress(Phase::Preparing);
            let result = installation.run(work, &shared.server, &pause, &mut |progress| {
                last = progress;
                *shared.lock().state() = State::Working(progress);
            });
            let mut inner = shared.lock();
            match result {
                Ok(_) => {
                    inner.check = Instant::now() + CHECK;
                    shared.settle(&mut inner);
                }
                Err(_) if inner.cancelled => {
                    drop(inner);
                    shared.cancel();
                }
                Err(Error::Paused) => *inner.state() = State::Paused(Progress { bytes_per_second: 0, ..last }),
                Err(Error::Failed(message)) => {
                    let retry = match installation.status() {
                        Ok(Status::Unfinished(_)) => Command::Resume(PRODUCT.into()),
                        Ok(Status::NotInstalled) => {
                            shared.place.forget_game();
                            command
                        }
                        _ => command,
                    };
                    *inner.state() = State::Failed { message, retry };
                }
            }
        });
    }

    /// Forgets unfinished work, or a failure.
    fn cancel(&self) {
        let missing = self.lock().missing;
        let result = if missing { Ok(()) } else { self.installation().cancel() };
        let gone = missing || matches!(self.installation().status(), Ok(Status::NotInstalled));
        if gone && result.is_ok() {
            self.place.forget_game();
        }
        let mut inner = self.lock();
        inner.check = Instant::now();
        match result {
            Ok(()) => self.settle(&mut inner),
            Err(error) => {
                *inner.state() = State::Failed { message: message(error), retry: Command::Resume(PRODUCT.into()) };
            }
        }
    }

    fn play(&self) {
        let result = Steam::find(&self.place.home).ok_or("No encuentro Steam".to_owned()).and_then(|steam| {
            let game = executable(&self.place.game())?;
            let played = play(&self.place, &steam, self.place.proton(PRODUCT).as_deref(), &game, &mut |step| {
                if matches!(step, Step::Opening(_)) {
                    *self.lock().state() = State::Running;
                }
            })?;
            if let Err(message) = played.record(&self.place.history(), None) {
                eprintln!("afk: {message}");
            }
            played.cleared?;
            if !played.status.success() && played.seconds < TOO_SOON {
                return Err(format!("El juego se ha cerrado nada más abrirse ({})", played.status));
            }
            Ok(())
        });
        let mut inner = self.lock();
        self.settle(&mut inner);
        if let Err(message) = result {
            *inner.state() = State::Failed { message, retry: Command::Play(PRODUCT.into()) };
        }
    }

    fn sign_in(&self, region: afk_ticket::Region, stop: &AtomicBool) {
        let _browsing = self.browsing.lock().unwrap_or_else(PoisonError::into_inner);
        let result = match (self.browser)(&self.place.home) {
            _ if stop.load(Ordering::Relaxed) => return,
            None => Err(NO_BROWSER.to_owned()),
            Some(browser) => login::sign_in(&browser, &self.place.browser_profile(), &(self.login_url)(region), stop),
        };
        // Outside the lock: a locked keyring takes its time.
        let result = result.and_then(|ticket| match ticket {
            Some(ticket) if !stop.load(Ordering::Relaxed) => self.place.sessions().save(&ticket, region).map(drop),
            _ => Ok(()),
        });
        let session = self.place.sessions().info();
        let mut inner = self.lock();
        if stop.load(Ordering::Relaxed) {
            return;
        }
        inner.signing = None;
        inner.session = session;
        inner.snapshot.account = match result {
            Ok(()) => account(session),
            Err(message) => Account::Failed(message),
        };
    }

    fn sign_out(&self) {
        let result = login::erase(&self.place.browser_profile()).and_then(|()| self.place.sessions().forget());
        let mut inner = self.lock();
        inner.session = self.place.sessions().info();
        inner.snapshot.account = match result {
            Ok(()) => account(inner.session),
            Err(message) => Account::Failed(message),
        };
    }

    /// Looks for a new version of AFK. Only one that was `asked` for says that
    /// it failed. Its thread is not awaited at the end.
    fn check_upgrade(self: &Arc<Self>, inner: &mut Inner, asked: bool) {
        inner.check_upgrade = Instant::now() + CHECK_UPGRADE;
        let shared = self.clone();
        thread::spawn(move || {
            let result = shared.source.newer();
            let mut inner = shared.lock();
            // The user may have asked, or begun the download, in the meantime.
            if !asked && !inner.can_check_upgrade() {
                return;
            }
            match result {
                Ok(release) => {
                    inner.snapshot.upgrade = match &release {
                        Some(release) => Upgrade::Available { version: release.version.clone() },
                        None => Upgrade::Current,
                    };
                    inner.release = release;
                }
                Err(message) => {
                    inner.check_upgrade = Instant::now() + CHECK_AGAIN;
                    if asked {
                        inner.snapshot.upgrade = Upgrade::Failed(message);
                    }
                }
            }
        });
    }

    /// Downloads the new version. Its thread is not awaited at the end either:
    /// what is left halfway is never used.
    fn upgrade(self: &Arc<Self>, inner: &mut Inner) {
        let (Upgrade::Available { .. }, Some(release)) = (&inner.snapshot.upgrade, inner.release.clone()) else { return };
        let (version, total) = (release.version.clone(), release.size.max(1));
        let downloading = move |done| Upgrade::Downloading { version: version.clone(), done, total };
        inner.snapshot.upgrade = downloading(0);
        let shared = self.clone();
        thread::spawn(move || {
            let result = shared.source.fetch(&shared.place, &release, &mut |done| {
                shared.lock().snapshot.upgrade = downloading(done);
            });
            shared.lock().snapshot.upgrade = match result {
                Ok(()) => Upgrade::Ready { version: release.version },
                Err(message) => Upgrade::Failed(message),
            };
        });
    }

    /// Notices what changes outside: cards, a sign-in, a new version.
    fn watch(self: &Arc<Self>) {
        let mut inner = self.lock();
        while !inner.closed {
            // Nothing to disturb the game for.
            if !matches!(inner.state(), State::Launching | State::Running) {
                drop(inner);
                self.look();
                inner = self.lock();
            }
            if inner.closed {
                break;
            }
            inner = self.closing.wait_timeout(inner, LOOK).unwrap_or_else(PoisonError::into_inner).0;
        }
    }

    fn look(self: &Arc<Self>) {
        let (locations, session) = (self.place.locations(), self.place.sessions().info());
        let protons = protons(&self.place);
        let browser = (self.browser)(&self.place.home).is_some();
        let mut inner = self.lock();
        inner.snapshot.locations = locations;
        inner.snapshot.browser = browser;
        inner.snapshot.games[0].protons = protons;
        if session != inner.session && inner.signing.is_none() {
            inner.session = session;
            inner.snapshot.account = account(session);
        }
        if inner.missing && matches!(inner.state(), State::Failed { .. }) {
            self.settle(&mut inner);
        }
        if inner.can_check_upgrade() && Instant::now() >= inner.check_upgrade {
            self.check_upgrade(&mut inner, false);
        }
        if *inner.state() != State::Ready || Instant::now() < inner.check {
            return;
        }
        drop(inner);
        let update = self.installation().update(&self.server);
        let mut inner = self.lock();
        inner.check = Instant::now() + if update.is_ok() { CHECK } else { CHECK_AGAIN };
        // It may have been opened, or be under repair, by now.
        if let (Ok(Some(release)), State::Ready) = (update, inner.state().clone()) {
            *inner.state() = State::UpdateAvailable { version: release.version, download: 0 };
        }
    }
}

fn protons(place: &Place) -> Vec<String> {
    let steam = Steam::find(&place.home);
    steam.map_or_else(Vec::new, |steam| steam.protons().into_iter().map(|proton| proton.name).collect())
}

fn account(session: Option<Info>) -> Account {
    match session {
        None => Account::SignedOut,
        Some(info) => Account::SignedIn {
            name: None,
            region: match info.region {
                afk_ticket::Region::Eu => Region::Eu,
                afk_ticket::Region::Us => Region::Us,
                afk_ticket::Region::Kr => Region::Kr,
            },
        },
    }
}

fn progress(phase: Phase) -> Progress {
    Progress { phase, done: 0, total: 0, bytes_per_second: 0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{browser, script, Folder, SAMPLE};
    use afk_engine::testing::Site;
    use afk_ticket::{Ticket, OK};
    use std::fs;

    struct Stage {
        folder: Folder,
        site: Site,
    }

    impl Stage {
        fn new() -> Self {
            Self { folder: Folder::new(), site: Site::new() }
        }

        fn place(&self) -> Place {
            let root = self.folder.path().to_owned();
            Place { data: root.join("data"), programs: root.clone(), home: root }
        }

        fn engine(&self) -> Engine {
            Engine::with(self.place(), self.site.server(), nowhere(), |_| None)
        }

        fn install(&self) -> Command {
            Command::Install {
                game: PRODUCT.into(),
                folder: self.folder.path().join("Games"),
                region: Region::Eu,
                language: "esES".into(),
                high_res: false,
            }
        }

        fn game(&self) -> std::path::PathBuf {
            self.folder.path().join("Games/WoW Forever")
        }

        /// A Steam with a Proton of scripts. The game is `body`.
        fn steam(&self, body: &str) {
            let root = self.folder.path();
            let proton = ".local/share/Steam/compatibilitytools.d/Fake";
            fs::create_dir_all(root.join(proton).join("files/bin")).unwrap();
            fs::create_dir_all(root.join(".local/share/Steam/steamapps")).unwrap();
            fs::write(root.join(proton).join("toolmanifest.vdf"), "").unwrap();
            fs::write(root.join("afk-bridge.exe"), "").unwrap();
            script(&self.folder, &format!("{proton}/files/bin/wineserver"), "");
            script(&self.folder, &format!("{proton}/files/bin/wine"), &format!("sed -n 2p >> '{}/asked'\necho '{OK}'", root.display()));
            script(&self.folder, &format!("{proton}/proton"), &format!(
                "mkdir -p \"$STEAM_COMPAT_DATA_PATH/pfx\"\ntouch \"$STEAM_COMPAT_DATA_PATH/pfx/system.reg\"\n[ $1 = run ] && exit\n{body}"
            ));
        }
    }

    /// Nobody answers there.
    fn nowhere() -> Source {
        Source::local("http://127.0.0.1:9/")
    }

    #[test]
    fn a_new_version_of_afk_is_found_and_left_ready() {
        let folder = Folder::new();
        let place = upgrade::tests::installed(&folder);
        let source = upgrade::tests::publish(upgrade::tests::NEW, false);
        let engine = Engine::with(place.clone(), Site::new().server(), source, |_| None);
        let version = || upgrade::tests::NEW.to_owned();
        // It is looked for without being asked, but not downloaded.
        wait(&engine, |s| s.upgrade == Upgrade::Available { version: version() });
        assert_eq!(upgrade::ready(&place), None);
        engine.send(Command::Upgrade);
        wait(&engine, |s| s.upgrade == Upgrade::Ready { version: version() });
        assert_eq!(upgrade::ready(&place), Some(version()));
        engine.close();
    }

    #[test]
    fn only_a_check_that_was_asked_for_says_that_it_failed() {
        let folder = Folder::new();
        let place = upgrade::tests::installed(&folder);
        let engine = Engine::with(place, Site::new().server(), nowhere(), |_| None);
        thread::sleep(Duration::from_millis(300));
        assert_eq!(engine.snapshot().upgrade, Upgrade::Unknown);
        engine.send(Command::CheckUpgrade);
        wait(&engine, |s| matches!(s.upgrade, Upgrade::Failed(_)));
        engine.close();
    }

    fn state(engine: &Engine) -> State {
        engine.snapshot().games[0].state.clone()
    }

    #[track_caller]
    fn wait(engine: &Engine, wanted: impl Fn(&Snapshot) -> bool) -> Snapshot {
        let until = Instant::now() + Duration::from_secs(20);
        loop {
            let snapshot = engine.snapshot();
            if wanted(&snapshot) {
                return snapshot;
            }
            assert!(Instant::now() < until, "still {snapshot:?}");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[track_caller]
    fn wait_state(engine: &Engine, wanted: impl Fn(&State) -> bool) -> State {
        wait(engine, |snapshot| wanted(&snapshot.games[0].state)).games[0].state.clone()
    }

    #[test]
    fn installs_and_offers_the_update_later() {
        let stage = Stage::new();
        stage.site.publish("1.0", 300);
        let engine = stage.engine();
        assert_eq!(state(&engine), State::NotInstalled);
        assert_eq!(engine.snapshot().locations[0].path, stage.folder.path().join("Games"));
        engine.send(Command::Play(PRODUCT.into()));
        assert_eq!(state(&engine), State::NotInstalled);
        engine.send(stage.install());
        assert!(matches!(state(&engine), State::Working(_)));
        let snapshot = wait(&engine, |snapshot| snapshot.games[0].state == State::Ready);
        assert_eq!(snapshot.games[0].installed_version.as_deref(), Some("1.0"));
        engine.close();

        stage.site.publish("1.1", 340);
        let engine = stage.engine();
        let found = wait_state(&engine, |state| matches!(state, State::UpdateAvailable { .. }));
        assert_eq!(found, State::UpdateAvailable { version: "1.1".into(), download: 0 });
        engine.send(Command::Update(PRODUCT.into()));
        wait(&engine, |snapshot| snapshot.games[0].installed_version.as_deref() == Some("1.1"));
        engine.send(Command::Verify(PRODUCT.into()));
        wait_state(&engine, |state| *state == State::Ready);
        engine.close();
    }

    #[test]
    fn a_download_survives_closing_and_can_be_cancelled() {
        let stage = Stage::new();
        stage.site.publish("1.0", 300);
        stage.site.hold(true);
        let engine = stage.engine();
        engine.send(stage.install());
        wait_state(&engine, |state| matches!(state, State::Working(p) if p.phase == Phase::Downloading));
        engine.send(Command::Pause(PRODUCT.into()));
        wait_state(&engine, |state| matches!(state, State::Paused(p) if p.total > 0));
        engine.send(Command::Resume(PRODUCT.into()));
        wait_state(&engine, |state| matches!(state, State::Working(p) if p.phase == Phase::Downloading));
        engine.close();
        assert!(matches!(state(&engine), State::Paused(_)));

        let engine = stage.engine();
        assert!(matches!(state(&engine), State::Paused(_)));
        engine.send(Command::Resume(PRODUCT.into()));
        wait_state(&engine, |state| matches!(state, State::Working(p) if p.phase == Phase::Downloading));
        engine.send(Command::Cancel(PRODUCT.into()));
        wait_state(&engine, |state| *state == State::NotInstalled);
        // What had arrived serves for the next attempt.
        stage.site.hold(false);
        engine.send(stage.install());
        wait_state(&engine, |state| *state == State::Ready);
        engine.close();
    }

    #[test]
    fn failures_can_be_repeated_or_dropped() {
        let stage = Stage::new();
        fs::create_dir_all(stage.game()).unwrap();
        fs::write(stage.game().join("photo.jpg"), "mine").unwrap();
        stage.site.publish("1.0", 50);
        let engine = stage.engine();
        engine.send(stage.install());
        let failure = wait_state(&engine, |state| matches!(state, State::Failed { .. }));
        assert!(matches!(&failure, State::Failed { retry, .. } if *retry == stage.install()));
        engine.send(Command::Cancel(PRODUCT.into()));
        wait_state(&engine, |state| *state == State::NotInstalled);
        fs::remove_file(stage.game().join("photo.jpg")).unwrap();
        engine.send(stage.install());
        wait_state(&engine, |state| *state == State::Ready);
        engine.close();

        // The card with the game is out, and then back.
        fs::rename(stage.folder.path().join("Games"), stage.folder.path().join("out")).unwrap();
        let engine = stage.engine();
        assert!(matches!(state(&engine), State::Failed { message, .. } if message.contains("microSD")));
        fs::rename(stage.folder.path().join("out"), stage.folder.path().join("Games")).unwrap();
        engine.send(Command::Resume(PRODUCT.into()));
        wait_state(&engine, |state| *state == State::Ready);
        engine.close();
    }

    fn sign_in(place: &Place) {
        let ticket = Ticket::parse(SAMPLE).unwrap();
        // No keyring here, so it goes to a file.
        place.sessions().save(&ticket, afk_ticket::Region::Eu).unwrap();
    }

    fn installed(stage: &Stage) -> Engine {
        stage.site.publish("1.0", 50);
        let engine = stage.engine();
        engine.send(stage.install());
        wait_state(&engine, |state| *state == State::Ready);
        engine
    }

    fn asked(root: &Path) -> String {
        fs::read_to_string(root.join("asked")).unwrap_or_default()
    }

    #[test]
    fn plays_and_removes_the_session_even_if_afk_closes() {
        let stage = Stage::new();
        let root = stage.folder.path();
        stage.steam(&format!("while [ ! -e '{}/quit' ]; do sleep 0.02; done", root.display()));
        sign_in(&stage.place());
        let engine = installed(&stage);
        assert_eq!(engine.snapshot().account, Account::SignedIn { name: None, region: Region::Eu });
        engine.send(Command::Play(PRODUCT.into()));
        assert_eq!(state(&engine), State::Launching);
        wait_state(&engine, |state| *state == State::Running);
        assert_eq!(asked(root), "store\n");
        engine.send(Command::Verify(PRODUCT.into()));
        assert_eq!(state(&engine), State::Running);
        thread::scope(|scope| {
            let closing = scope.spawn(|| engine.close());
            thread::sleep(Duration::from_millis(100));
            assert!(!closing.is_finished());
            fs::write(root.join("quit"), "").unwrap();
        });
        assert_eq!(asked(root), "store\nclear\n");
        assert_eq!(state(&engine), State::Ready);
    }

    #[test]
    fn says_why_the_game_does_not_open() {
        let stage = Stage::new();
        stage.steam("exit 3");
        let engine = installed(&stage);
        let failure = |part: &str| {
            engine.send(Command::Play(PRODUCT.into()));
            wait_state(&engine, |state| matches!(state, State::Failed { message, .. } if message.contains(part)));
        };
        failure("No hay sesión");
        sign_in(&stage.place());
        failure("nada más abrirse");
        assert_eq!(asked(stage.folder.path()), "store\nclear\n");
        engine.send(Command::SignOut);
        engine.close();
        assert_eq!(engine.snapshot().account, Account::SignedOut);
        assert!(stage.place().sessions().info().is_none());
    }

    #[test]
    fn opens_with_the_chosen_proton_and_no_other() {
        let stage = Stage::new();
        stage.steam("sleep 0.1; exit 3");
        sign_in(&stage.place());
        let engine = installed(&stage);
        assert_eq!(engine.snapshot().games[0].protons, ["Fake"]);
        assert_eq!(engine.snapshot().games[0].proton, None);
        let choose = |engine: &Engine, name: Option<&str>| {
            engine.send(Command::SetProton { game: PRODUCT.into(), proton: name.map(Into::into) });
        };
        choose(&engine, Some("Gone"));
        engine.close();

        // It is remembered, and not replaced behind the user's back.
        let engine = stage.engine();
        assert_eq!(engine.snapshot().games[0].proton.as_deref(), Some("Gone"));
        engine.send(Command::Play(PRODUCT.into()));
        wait_state(&engine, |state| matches!(state, State::Failed { message, .. } if message.contains("«Gone»")));
        assert_eq!(asked(stage.folder.path()), "");
        for name in [Some("Fake"), None] {
            choose(&engine, name);
            assert_eq!(stage.place().proton(PRODUCT).as_deref(), name);
            engine.send(Command::Play(PRODUCT.into()));
            wait_state(&engine, |state| matches!(state, State::Failed { message, .. } if message.contains("nada más abrirse")));
        }
        assert_eq!(asked(stage.folder.path()), "store\nclear\nstore\nclear\n");
        engine.close();
    }

    #[test]
    fn signs_in_through_the_browser() {
        let stage = Stage::new();
        // Without one, it says what to install.
        let engine = stage.engine();
        engine.send(Command::SignIn(Region::Eu));
        wait(&engine, |snapshot| matches!(&snapshot.account, Account::Failed(message) if message.contains("Chromium")));
        engine.close();

        // The stand-in is left in the home folder, where the finder looks.
        let fake = browser(&stage.folder, &format!("http://localhost:0/?ST={SAMPLE}"));
        let engine = Engine::with(stage.place(), stage.site.server(), nowhere(), |home| {
            Some(Browser { program: home.join("browser"), flatpak: None })
        });
        assert!(fake.program.is_file());
        engine.send(Command::SignIn(Region::Us));
        assert_eq!(engine.snapshot().account, Account::SigningIn);
        wait(&engine, |snapshot| snapshot.account == Account::SignedIn { name: None, region: Region::Us });
        engine.close();
    }

    #[test]
    fn an_abandoned_sign_in_keeps_what_there_was() {
        let stage = Stage::new();
        sign_in(&stage.place());
        browser(&stage.folder, "https://eu.battle.net/login");
        let engine = Engine::with(stage.place(), stage.site.server(), nowhere(), |home| {
            Some(Browser { program: home.join("browser"), flatpak: None })
        });
        engine.send(Command::SignIn(Region::Kr));
        assert_eq!(engine.snapshot().account, Account::SigningIn);
        engine.send(Command::SignOut);
        assert_eq!(engine.snapshot().account, Account::SignedIn { name: None, region: Region::Eu });
        engine.close();
        assert!(stage.place().sessions().load().is_ok());
    }
}
