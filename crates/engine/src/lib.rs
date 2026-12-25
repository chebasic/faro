//! Installs, updates and repairs World of Warcraft: Forever from Blizzard's
//! own servers, without the Battle.net app.
//!
//! Only public files are involved: nothing here knows about accounts.

mod artwork;
mod blte;
mod casc;
mod index;
mod install;
mod key;
mod manifest;
mod net;
mod text;
/// A made-up game and its server, for the tests of whoever uses this crate.
#[cfg(any(test, feature = "testing"))]
pub mod testing;

pub use artwork::{Picture, Wanted, fetch as fetch_artwork};
pub use install::{Choice, Installation, Installed, LANGUAGES, PRODUCT, Status, Work, free_space};
pub use net::{Release, Server};

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The user asked to stop. Everything so far is kept.
    Paused,
    /// What went wrong, for the user.
    Failed(String),
}

pub type Outcome<T = ()> = Result<T, Error>;

fn fail<T>(message: impl Into<String>) -> Outcome<T> {
    Err(Error::Failed(message.into()))
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Failed(match error.kind() {
            io::ErrorKind::StorageFull => "No queda espacio en el disco".into(),
            io::ErrorKind::PermissionDenied => "No hay permiso para escribir en la carpeta del juego".into(),
            io::ErrorKind::ReadOnlyFilesystem => "El disco es de solo lectura".into(),
            _ => format!("Error del disco: {error}"),
        })
    }
}

/// Stops the work from another thread.
#[derive(Clone, Default)]
pub struct Pause(Arc<AtomicBool>);

impl Pause {
    pub fn stop(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    fn check(&self) -> Outcome {
        if self.0.load(Ordering::Relaxed) { Err(Error::Paused) } else { Ok(()) }
    }
}

/// Replaces a file whole: a power cut leaves the old one or the new one.
fn write_file(path: &Path, data: &[u8]) -> Outcome {
    let folder = path.parent().unwrap();
    fs::create_dir_all(folder)?;
    let mut name = path.file_name().unwrap().to_owned();
    name.push(".faro-tmp");
    let temporary = path.with_file_name(name);
    let mut file = File::create(&temporary)?;
    file.write_all(data)?;
    file.sync_all()?;
    fs::rename(&temporary, path)?;
    sync_folder(folder)
}

fn sync_folder(folder: &Path) -> Outcome {
    Ok(File::open(folder)?.sync_all()?)
}
