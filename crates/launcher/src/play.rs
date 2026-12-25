//! One launch of the game, from the kept session to its end.

use crate::launch::Launcher;
use crate::place::{message, Place};
use crate::session::{now, private_folder};
use crate::steam::{Runtime, Steam};
use afk_engine::{Installation, Status};
use afk_ticket::Request;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;
use std::process::ExitStatus;

pub enum Step<'a> {
    /// Proton, by name, gets its folder ready.
    Preparing(&'a str),
    /// The game starts, with a sign-in this many seconds old.
    Opening(u64),
}

pub struct Played {
    started: u64,
    age: u64,
    pub seconds: u64,
    pub status: ExitStatus,
    /// Whether the ticket is gone from Wine.
    pub cleared: Result<(), String>,
}

/// Opens the game and waits until it closes.
pub fn play(
    place: &Place,
    steam: &Steam,
    proton: Option<&str>,
    game: &Path,
    step: &mut dyn FnMut(Step),
) -> Result<Played, String> {
    let protons = steam.protons();
    let proton = match proton {
        Some(name) => protons.iter().find(|proton| proton.name == name).ok_or_else(|| {
            format!("No encuentro «{name}» en Steam. Vuelve a instalarlo o elige otro Proton")
        })?,
        None => protons
            .iter()
            .find(|proton| !matches!(proton.runtime, Runtime::Missing(_)))
            .or(protons.first())
            .ok_or("Falta Proton. Instala «Proton Experimental» desde Steam")?,
    };
    let bridge = place.bridge()?;
    // AFK's own installations are not opened halfway through an update.
    let installation = Installation::new(game.parent().and_then(Path::parent).ok_or("Carpeta del juego no válida")?);
    let _in_use = match installation.status().map_err(message)? {
        Status::NotInstalled => None,
        Status::Unfinished(_) => return Err("La instalación no ha terminado".into()),
        Status::Installed(_) => Some(installation.lock().map_err(message)?),
    };
    let (ticket, info) = place.sessions().load()?;

    private_folder(&place.data)?;
    let lock = OpenOptions::new().create(true).append(true).open(place.data.join("lock")).map_err(|e| e.to_string())?;
    lock.try_lock().map_err(|_| "AFK ya tiene el juego abierto")?;
    let data = place.data.join("proton");
    private_folder(&data)?;

    let launcher = Launcher { proton, steam: &steam.root, data: &data, bridge: &bridge, game };
    step(Step::Preparing(&proton.name));
    launcher.prepare()?;
    launcher.ask_bridge(&Request::Store(ticket, info.region))?;
    let started = now();
    let age = started.saturating_sub(info.since);
    step(Step::Opening(age));
    let result = launcher.play();
    // Whatever happened, the ticket does not stay in the prefix.
    let cleared = launcher
        .ask_bridge(&Request::Clear)
        .map_err(|error| format!("La sesión no se ha borrado de Wine: {error}"));
    Ok(Played { started, age, seconds: now().saturating_sub(started), status: result?, cleared })
}

impl Played {
    /// Times and an answer only. Nothing here identifies the account.
    pub fn record(&self, path: &Path, entered: Option<bool>) -> Result<(), String> {
        let entered = entered.map_or("?", |yes| if yes { "si" } else { "no" });
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .and_then(|mut file| writeln!(file, "{}\t{}\t{}\t{entered}", self.started, self.age, self.seconds))
            .map_err(|error| format!("No puedo guardar el resultado: {error}"))
    }
}
