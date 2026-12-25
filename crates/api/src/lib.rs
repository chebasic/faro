//! The contract between AFK's interface and its engine.
//!
//! The interface draws the latest [`Snapshot`] and sends [`Command`]s. It never
//! touches the disk, the network or a credential. The engine never draws.

use std::path::PathBuf;

/// Implemented by the engine, and by a demo without network for the interface.
pub trait Backend: Send + Sync {
    /// The current state. Cheap and never blocks, so it can be read on a timer.
    fn snapshot(&self) -> Snapshot;

    /// Starts something and returns at once. Its result shows in later
    /// snapshots. A command that makes no sense now is ignored.
    fn send(&self, command: Command);
}

#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    pub account: Account,
    /// In the order to show them.
    pub games: Vec<Game>,
    /// Where a game can be installed: the internal drive, a microSD card.
    pub locations: Vec<Location>,
    /// There is a browser to sign in with.
    pub browser: bool,
    pub upgrade: Upgrade,
}

/// A new version of AFK itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Upgrade {
    /// This copy was not made by the installer, so it does not replace itself.
    Unsupported,
    /// Nobody has asked yet.
    Unknown,
    Checking,
    /// This is the newest version.
    Current,
    Available { version: String },
    /// `total` is never zero.
    Downloading { version: String, done: u64, total: u64 },
    /// It takes effect the next time AFK opens.
    Ready { version: String },
    /// What went wrong, for the user.
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Account {
    SignedOut,
    /// Waiting for the user on Battle.net's own page.
    SigningIn,
    /// `name` is a BattleTag when it is known.
    SignedIn { name: Option<String>, region: Region },
    /// The kept session no longer works. The user must sign in again.
    Expired,
    Failed(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Game {
    /// Blizzard's product code, such as `wowf`.
    pub id: String,
    pub title: String,
    pub description: String,
    pub artwork: Artwork,
    pub installed_version: Option<String>,
    pub state: State,
    /// What an installation takes, without and with the optional textures.
    pub size: u64,
    pub size_high_res: Option<u64>,
    /// The Proton builds installed in Steam, the preferred one first.
    pub protons: Vec<String>,
    /// The one picked for this game, which may be gone from `protons`. `None`
    /// leaves the choice to the engine.
    pub proton: Option<String>,
}

/// Local image files. `None` until downloaded, or when there is no such image.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Artwork {
    /// Wide, fills the screen behind the shelf.
    pub hero: Option<PathBuf>,
    /// The tile on the shelf.
    pub tile: Option<PathBuf>,
    /// The title as an image with transparency.
    pub logo: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum State {
    /// Listed, but AFK cannot install or open it yet.
    Unavailable,
    NotInstalled,
    Working(Progress),
    /// Stopped by the user, or by closing AFK. It resumes where it was.
    Paused(Progress),
    /// Playable once updated.
    /// `download` is zero while it is not known.
    UpdateAvailable { version: String, download: u64 },
    Ready,
    Launching,
    Running,
    /// What went wrong, for the user. `retry` repeats the failed work.
    Failed { message: String, retry: Command },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Progress {
    pub phase: Phase,
    pub done: u64,
    /// Zero while it is not known yet.
    pub total: u64,
    pub bytes_per_second: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Preparing,
    Downloading,
    Verifying,
    Finishing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Location {
    pub name: String,
    pub path: PathBuf,
    pub free: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Region {
    Eu,
    Us,
    Kr,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    SignIn(Region),
    SignOut,
    /// Into one of the locations. The region is the one to play in.
    Install { game: String, folder: PathBuf, region: Region, language: String, high_res: bool },
    Update(String),
    Verify(String),
    Pause(String),
    Resume(String),
    /// Stops the work and forgets it. What was downloaded stays on disk.
    Cancel(String),
    Play(String),
    /// Which Proton opens the game from now on.
    SetProton { game: String, proton: Option<String> },
    /// Asks whether there is a new version of AFK.
    CheckUpgrade,
    /// Downloads it, to use it the next time AFK opens.
    Upgrade,
}
