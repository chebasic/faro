//! A made-up engine: no network, no disk. It walks through every state so the
//! interface can be tried and photographed. Time advances only when it is
//! asked for a snapshot.

use std::sync::Mutex;
use std::time::Instant;

use afk_api::{
    Account, Artwork, Backend, Command, Game, Location, Phase, Progress, Region, Snapshot, State,
    Upgrade,
};

const SIZE: u64 = 50_600_000_000;
const SIZE_HIGH_RES: u64 = 90_300_000_000;
const VERSION: &str = "1.60.1";
/// A made-up version of AFK, and what it takes.
const NEW_AFK: &str = "9.0.0";
const AFK_SIZE: u64 = 20_000_000;

/// Shown as download speed. Time runs faster than the numbers say.
const SPEED: u64 = 42_500_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DemoState {
    NotInstalled,
    Working,
    Paused,
    Update,
    Ready,
    Launching,
    Running,
    Error,
}

impl DemoState {
    pub const ALL: &'static [Self] = &[
        Self::NotInstalled,
        Self::Working,
        Self::Paused,
        Self::Update,
        Self::Ready,
        Self::Launching,
        Self::Running,
        Self::Error,
    ];

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|v| v.name() == s)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::NotInstalled => "not-installed",
            Self::Working => "working",
            Self::Paused => "paused",
            Self::Update => "update",
            Self::Ready => "ready",
            Self::Launching => "launching",
            Self::Running => "running",
            Self::Error => "error",
        }
    }
}

pub const ACCOUNTS: &[&str] = &["signed-out", "signing-in", "signed-in", "expired", "failed"];

#[derive(Debug, Clone)]
pub struct Options {
    pub state: DemoState,
    /// One of [`ACCOUNTS`]. By default it follows the state.
    pub account: Option<String>,
    pub games: usize,
    /// Nothing advances, for screenshots.
    pub freeze: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            state: DemoState::NotInstalled,
            account: None,
            games: 1,
            freeze: false,
        }
    }
}

struct Inner {
    snapshot: Snapshot,
    /// Seconds spent in the current state of each game.
    elapsed: Vec<f64>,
    signing: f64,
    region: Region,
    last: Instant,
}

pub struct Demo {
    inner: Mutex<Inner>,
    freeze: bool,
}

fn working(phase: Phase, done: u64, total: u64) -> Progress {
    let bytes_per_second = match phase {
        Phase::Downloading => SPEED,
        Phase::Verifying => 310_000_000,
        _ => 0,
    };
    Progress {
        phase,
        done,
        total,
        bytes_per_second,
    }
}

fn game(id: &str, title: &str, description: &str, state: State) -> Game {
    let installed = matches!(
        state,
        State::UpdateAvailable { .. } | State::Ready | State::Launching | State::Running
    );
    Game {
        id: id.into(),
        title: title.into(),
        description: description.into(),
        artwork: Artwork::default(),
        installed_version: installed.then(|| VERSION.into()),
        state,
        size: SIZE,
        size_high_res: Some(SIZE_HIGH_RES),
        protons: ["Proton - Experimental", "Proton 10.0", "GE-Proton10-1"]
            .map(Into::into)
            .into(),
        proton: None,
    }
}

impl Demo {
    pub fn new(options: Options) -> Self {
        let id = "wowf";
        let part = SIZE * 42 / 100;
        let state = match options.state {
            DemoState::NotInstalled => State::NotInstalled,
            DemoState::Working => State::Working(working(Phase::Downloading, part, SIZE)),
            DemoState::Paused => State::Paused(Progress {
                bytes_per_second: 0,
                ..working(Phase::Downloading, part, SIZE)
            }),
            DemoState::Update => State::UpdateAvailable {
                version: "1.60.2".into(),
                download: 1_840_000_000,
            },
            DemoState::Ready => State::Ready,
            DemoState::Launching => State::Launching,
            DemoState::Running => State::Running,
            DemoState::Error => State::Failed {
                message: "Se ha cortado la conexión durante la descarga. \
                          Comprueba la red e inténtalo otra vez."
                    .into(),
                retry: Command::Resume(id.into()),
            },
        };
        let account = options.account.as_deref().unwrap_or(match options.state {
            DemoState::NotInstalled => "signed-out",
            _ => "signed-in",
        });
        let account = match account {
            "signing-in" => Account::SigningIn,
            "signed-in" => signed_in(Region::Eu),
            "expired" => Account::Expired,
            "failed" => Account::Failed("Battle.net no respondió a tiempo.".into()),
            _ => Account::SignedOut,
        };

        let mut games = vec![game(
            id,
            "WoW: Forever",
            "El mundo de Azeroth, para siempre. Esta es una demostración: no se descarga \
             ni se abre nada.",
            state,
        )];
        // Made-up titles to fill the shelf.
        let others = [
            ("niebla", "Costa de Niebla", State::Ready),
            ("cumbres", "Cumbres", State::NotInstalled),
            ("ambar", "Valle Ámbar", State::Ready),
            ("abismo", "Abisal", State::NotInstalled),
            ("aurora", "Aurora", State::Ready),
        ];
        for (id, title, state) in others.into_iter().take(options.games.saturating_sub(1)) {
            games.push(game(
                id,
                title,
                "Título inventado para la demostración.",
                state,
            ));
        }

        let location = |name: &str, path: &str, free| Location {
            name: name.into(),
            path: path.into(),
            free,
        };
        let elapsed = vec![0.0; games.len()];
        Demo {
            inner: Mutex::new(Inner {
                snapshot: Snapshot {
                    account,
                    games,
                    locations: vec![
                        location("Interna", "/home/deck/Games", 212_400_000_000),
                        location("microSD", "/run/media/deck/SD/Games", 61_000_000_000),
                    ],
                    browser: true,
                    upgrade: Upgrade::Unknown,
                },
                elapsed,
                signing: 0.0,
                region: Region::Eu,
                last: Instant::now(),
            }),
            freeze: options.freeze,
        }
    }
}

fn signed_in(region: Region) -> Account {
    Account::SignedIn {
        name: Some("Viajera#2041".into()),
        region,
    }
}

fn downloading(done: u64) -> Upgrade {
    Upgrade::Downloading {
        version: NEW_AFK.into(),
        done,
        total: AFK_SIZE,
    }
}

impl Inner {
    fn advance(&mut self, seconds: f64) {
        if let Upgrade::Downloading { done, .. } = &self.snapshot.upgrade {
            // About four seconds.
            let done = done + (AFK_SIZE as f64 * seconds / 4.0) as u64;
            self.snapshot.upgrade = match done {
                done if done < AFK_SIZE => downloading(done),
                _ => Upgrade::Ready {
                    version: NEW_AFK.into(),
                },
            };
        }
        if self.snapshot.account == Account::SigningIn {
            self.signing += seconds;
            if self.signing > 4.0 {
                self.snapshot.account = signed_in(self.region);
            }
        }
        for (game, elapsed) in self.snapshot.games.iter_mut().zip(&mut self.elapsed) {
            *elapsed += seconds;
            let next = match &game.state {
                State::Working(p) => Some(step(p, seconds, *elapsed)),
                State::Launching if *elapsed > 3.0 => Some(State::Running),
                State::Running if *elapsed > 12.0 => Some(State::Ready),
                _ => None,
            };
            if let Some(next) = next {
                if std::mem::discriminant(&next) != std::mem::discriminant(&game.state) {
                    *elapsed = 0.0;
                }
                if next == State::Ready {
                    game.installed_version = Some(VERSION.into());
                }
                game.state = next;
            }
        }
    }
}

/// Preparing 2 s, downloading about 20 s, verifying 6 s, finishing 2 s.
fn step(p: &Progress, seconds: f64, elapsed: f64) -> State {
    let advanced = |duration: f64| p.done + (p.total as f64 * seconds / duration) as u64;
    State::Working(match p.phase {
        Phase::Preparing if elapsed > 2.0 => working(Phase::Downloading, 0, p.total),
        Phase::Downloading => match advanced(20.0) {
            done if done >= p.total => working(Phase::Verifying, 0, p.total),
            done => working(Phase::Downloading, done, p.total),
        },
        Phase::Verifying => match advanced(6.0) {
            done if done >= p.total => working(Phase::Finishing, p.total, p.total),
            done => working(Phase::Verifying, done, p.total),
        },
        // `elapsed` counts the whole time working.
        Phase::Finishing if elapsed > 1.0 && p.done >= p.total => return State::Ready,
        _ => *p,
    })
}

impl Backend for Demo {
    fn snapshot(&self) -> Snapshot {
        let mut inner = self.inner.lock().expect("demo");
        let now = Instant::now();
        let seconds = now.duration_since(inner.last).as_secs_f64();
        inner.last = now;
        if !self.freeze {
            inner.advance(seconds);
        }
        inner.snapshot.clone()
    }

    fn send(&self, command: Command) {
        let mut inner = self.inner.lock().expect("demo");
        let inner = &mut *inner;
        match &command {
            Command::SignIn(region) => {
                inner.region = *region;
                inner.signing = 0.0;
                inner.snapshot.account = Account::SigningIn;
                return;
            }
            Command::SignOut => {
                inner.snapshot.account = Account::SignedOut;
                return;
            }
            Command::CheckUpgrade => {
                inner.snapshot.upgrade = Upgrade::Available {
                    version: NEW_AFK.into(),
                };
                return;
            }
            Command::Upgrade => {
                if matches!(inner.snapshot.upgrade, Upgrade::Available { .. }) {
                    inner.snapshot.upgrade = downloading(0);
                }
                return;
            }
            Command::SetProton { game, proton } => {
                if let Some(g) = inner.snapshot.games.iter_mut().find(|g| &g.id == game) {
                    g.proton = proton.clone();
                }
                return;
            }
            _ => {}
        }
        let id = match &command {
            Command::Install { game, .. } => game,
            Command::Update(g)
            | Command::Verify(g)
            | Command::Pause(g)
            | Command::Resume(g)
            | Command::Cancel(g)
            | Command::Play(g) => g,
            Command::SignIn(_)
            | Command::SignOut
            | Command::SetProton { .. }
            | Command::CheckUpgrade
            | Command::Upgrade => return,
        };
        let Some(i) = inner.snapshot.games.iter().position(|g| &g.id == id) else {
            return;
        };
        let game = &mut inner.snapshot.games[i];
        let next = match (&command, &game.state) {
            (Command::Install { high_res, .. }, State::NotInstalled) => {
                let size = if *high_res { SIZE_HIGH_RES } else { SIZE };
                Some(State::Working(working(Phase::Preparing, 0, size)))
            }
            (Command::Update(_), State::UpdateAvailable { download, .. }) => {
                Some(State::Working(working(Phase::Downloading, 0, *download)))
            }
            (
                Command::Verify(_),
                State::Ready | State::UpdateAvailable { .. } | State::Failed { .. },
            ) => Some(State::Working(working(Phase::Verifying, 0, game.size))),
            (Command::Pause(_), State::Working(p)) => Some(State::Paused(Progress {
                bytes_per_second: 0,
                ..*p
            })),
            (Command::Resume(_), State::Paused(p)) => {
                Some(State::Working(working(p.phase, p.done, p.total)))
            }
            (Command::Resume(_), State::Failed { .. }) => Some(State::Working(working(
                Phase::Downloading,
                game.size * 42 / 100,
                game.size,
            ))),
            (Command::Cancel(_), State::Working(_) | State::Paused(_) | State::Failed { .. }) => {
                Some(match game.installed_version {
                    Some(_) => State::Ready,
                    None => State::NotInstalled,
                })
            }
            (Command::Play(_), State::Ready) => Some(State::Launching),
            _ => None,
        };
        if let Some(next) = next {
            game.state = next;
            inner.elapsed[i] = 0.0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(demo: &Demo, seconds: u32) -> State {
        let mut inner = demo.inner.lock().expect("demo");
        for _ in 0..seconds * 4 {
            inner.advance(0.25);
        }
        inner.snapshot.games[0].state.clone()
    }

    #[test]
    fn an_installation_ends_ready_to_play() {
        let demo = Demo::new(Options::default());
        demo.send(Command::Install {
            game: "wowf".into(),
            folder: "/x".into(),
            region: Region::Eu,
            language: "esES".into(),
            high_res: false,
        });
        assert!(matches!(run(&demo, 1), State::Working(p) if p.phase == Phase::Preparing));
        assert!(matches!(run(&demo, 5), State::Working(p) if p.phase == Phase::Downloading));
        assert_eq!(run(&demo, 40), State::Ready);
        demo.send(Command::Play("wowf".into()));
        assert_eq!(run(&demo, 4), State::Running);
        assert_eq!(run(&demo, 13), State::Ready);
    }
}
