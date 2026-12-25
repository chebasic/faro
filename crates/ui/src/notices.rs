//! What happened while the user was not looking: finished downloads, failures,
//! updates and an expired session. Worked out by comparing one snapshot with
//! the next, and kept while AFK is open.

use std::collections::{HashMap, HashSet};

use afk_api::{Account, Game, Phase, Snapshot, State, Upgrade};

/// What the side menu has room for.
const KEPT: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    News,
    Good,
    Bad,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub title: String,
    pub text: String,
    pub tone: Tone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Seen {
    Idle,
    /// Whether anything had to be downloaded.
    Working(bool),
    Update,
    Failed,
}

#[derive(Debug, Clone, Default)]
pub struct Notices {
    /// Newest first.
    list: Vec<Notice>,
    unread: usize,
    games: HashMap<String, Seen>,
    /// Games whose work the user called off: its end is no news.
    cancelled: HashSet<String>,
    expired: bool,
    /// The last word on a new version of AFK.
    upgrade: Option<Upgrade>,
}

impl Notices {
    pub fn list(&self) -> &[Notice] {
        &self.list
    }

    pub fn unread(&self) -> usize {
        self.unread
    }

    pub fn read(&mut self) {
        self.unread = 0;
    }

    pub fn clear(&mut self) {
        self.list.clear();
        self.unread = 0;
    }

    pub fn cancel(&mut self, game: &str) {
        self.cancelled.insert(game.into());
    }

    /// With `auto`, a new version of AFK is no news until it is downloaded.
    pub fn observe(&mut self, s: &Snapshot, auto: bool) {
        for game in &s.games {
            self.game(game);
        }
        let expired = s.account == Account::Expired;
        if expired && !self.expired {
            self.push("Tu sesión ha caducado", "Vuelve a iniciar sesión.", true);
        }
        self.expired = expired;
        self.upgrade(&s.upgrade, auto);
    }

    fn upgrade(&mut self, now: &Upgrade, auto: bool) {
        let (title, text) = match now {
            Upgrade::Available { version } if !auto => (
                format!("Hay una versión nueva: AFK {version}"),
                "Descárgala en el menú de AFK.",
            ),
            Upgrade::Ready { version } => (
                format!("AFK {version} está lista"),
                "Se usará la próxima vez que abras AFK.",
            ),
            _ => return,
        };
        // Looking again finds the same one.
        if self.upgrade.as_ref() != Some(now) {
            self.upgrade = Some(now.clone());
            self.push(&title, text, false);
        }
    }

    fn game(&mut self, game: &Game) {
        let before = self.games.get(&game.id).copied();
        let now = match &game.state {
            State::Working(p) => {
                Seen::Working(p.phase == Phase::Downloading || before == Some(Seen::Working(true)))
            }
            State::UpdateAvailable { .. } => Seen::Update,
            State::Failed { .. } => Seen::Failed,
            _ => Seen::Idle,
        };
        if before == Some(now) {
            return;
        }
        self.games.insert(game.id.clone(), now);
        if matches!(now, Seen::Working(_)) {
            return;
        }
        let cancelled = self.cancelled.remove(&game.id);
        match &game.state {
            State::Ready if !cancelled => match before {
                Some(Seen::Working(true)) => {
                    self.push("Descarga completada", &ready(game), false);
                }
                Some(Seen::Working(false)) => {
                    self.push("Archivos revisados", &ready(game), false);
                }
                _ => {}
            },
            State::UpdateAvailable { version, .. } => {
                let text = format!("{}: versión {version}.", game.title);
                self.push("Actualización disponible", &text, false);
            }
            State::Failed { message, .. } => {
                let text = format!("{}: {message}", game.title);
                self.push("Algo ha fallado", &text, true);
            }
            _ => {}
        }
    }

    fn push(&mut self, title: &str, text: &str, bad: bool) {
        self.list.insert(
            0,
            Notice {
                title: title.into(),
                text: text.into(),
                tone: if bad { Tone::Bad } else { Tone::News },
            },
        );
        self.list.truncate(KEPT);
        self.unread = (self.unread + 1).min(KEPT);
    }
}

fn ready(game: &Game) -> String {
    format!("{} está listo para jugar.", game.title)
}
