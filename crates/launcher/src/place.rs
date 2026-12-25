//! Where everything is: AFK's own files, the game and the disks it can go to.

use crate::session::{private_folder, Sessions};
use crate::steam::{self, Steam};
use afk_api::Location;
use afk_engine::{free_space, Error};
use std::fs;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

const NAME: &str = "WoW Forever";

#[derive(Clone)]
pub struct Place {
    pub home: PathBuf,
    pub data: PathBuf,
    /// AFK's programs.
    pub programs: PathBuf,
}

impl Place {
    pub fn find() -> Result<Self, String> {
        let folder = |name| std::env::var_os(name).map(PathBuf::from).filter(|path| path.is_absolute());
        let home = folder("HOME").ok_or("HOME no está definido")?;
        let data = folder("XDG_DATA_HOME").unwrap_or_else(|| home.join(".local/share")).join("faro");
        let program = std::env::current_exe().and_then(|path| path.canonicalize()).map_err(|error| error.to_string())?;
        let programs = program.parent().unwrap_or(Path::new("/")).to_owned();
        Ok(Self { home, data, programs })
    }

    pub fn sessions(&self) -> Sessions {
        Sessions::new(self.data.join("session"))
    }

    /// The sign-in browser's data, there only while it is open.
    pub fn browser_profile(&self) -> PathBuf {
        self.data.join("browser")
    }

    pub fn history(&self) -> PathBuf {
        self.data.join("launches.tsv")
    }

    /// The Windows program that hands over the session, shipped next to AFK.
    pub fn bridge(&self) -> Result<PathBuf, String> {
        let path = self.programs.join("afk-bridge.exe");
        if path.is_file() { Ok(path) } else { Err("Falta afk-bridge.exe. Debe estar junto a AFK".into()) }
    }

    /// Where the game is, or where it goes unless told otherwise.
    pub fn game(&self) -> PathBuf {
        self.chosen_game().unwrap_or_else(|| self.home.join("Games").join(NAME))
    }

    /// The folder picked for the last installation.
    pub fn chosen_game(&self) -> Option<PathBuf> {
        let path = PathBuf::from(std::ffi::OsString::from_vec(fs::read(self.data.join("game")).ok()?));
        path.is_absolute().then_some(path)
    }

    pub fn remember_game(&self, folder: &Path) -> Result<(), String> {
        self.keep("game", folder.as_os_str().as_bytes())
    }

    fn keep(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        private_folder(&self.data)?;
        let (path, new) = (self.data.join(name), self.data.join(format!("{name}.new")));
        fs::write(&new, bytes)
            .and_then(|()| fs::rename(&new, &path))
            .map_err(|error| format!("No puedo guardar {}: {error}", path.display()))
    }

    pub fn forget_game(&self) {
        let _ = fs::remove_file(self.data.join("game"));
    }

    /// The Proton picked for a game, by name. `None` when it is automatic.
    pub fn proton(&self, game: &str) -> Option<String> {
        fs::read_to_string(self.data.join(format!("proton.{game}"))).ok().filter(|name| !name.is_empty())
    }

    pub fn remember_proton(&self, game: &str, proton: Option<&str>) -> Result<(), String> {
        self.keep(&format!("proton.{game}"), proton.unwrap_or_default().as_bytes())
    }

    /// The internal drive and the cards and drives that are in now.
    pub fn locations(&self) -> Vec<Location> {
        let mounts = fs::read("/proc/self/mounts").unwrap_or_default();
        let inside = [("Interna".to_owned(), self.home.clone())];
        inside
            .into_iter()
            .chain(removable(&mounts))
            .filter_map(|(name, disk)| Some(Location { name, free: free_space(&disk).ok()?, path: disk.join("Games") }))
            .collect()
    }

    /// The game's folder inside one of those locations.
    pub fn inside(location: &Path) -> PathBuf {
        location.join(NAME)
    }
}

/// Writable disks that SteamOS mounts for the user, from Linux's own list.
fn removable(mounts: &[u8]) -> Vec<(String, PathBuf)> {
    let mut found = Vec::new();
    for line in mounts.split(|byte| *byte == b'\n') {
        let mut fields = line.split(|byte| *byte == b' ');
        let (Some(device), Some(folder), Some(_), Some(options)) = (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let folder = PathBuf::from(std::ffi::OsString::from_vec(unescape(folder)));
        let writable = options.split(|byte| *byte == b',').any(|option| option == b"rw");
        if !writable || !folder.starts_with("/run/media") || found.iter().any(|(_, known)| *known == folder) {
            continue;
        }
        let card = device.starts_with(b"/dev/mmcblk");
        found.push((if card { "microSD" } else { "Disco externo" }.to_owned(), folder));
    }
    found
}

/// Spaces and the like come as `\040`.
fn unescape(text: &[u8]) -> Vec<u8> {
    let (mut out, mut rest) = (Vec::new(), text);
    while let Some((first, after)) = rest.split_first() {
        let code = after.get(..3).and_then(|digits| u8::from_str_radix(std::str::from_utf8(digits).ok()?, 8).ok());
        match code {
            Some(byte) if *first == b'\\' => {
                out.push(byte);
                rest = &after[3..];
            }
            _ => {
                out.push(*first);
                rest = after;
            }
        }
    }
    out
}

/// The executable in the folder given, in AFK's own or in one of Steam's.
pub fn game_with(place: &Place, steam: &Steam, folder: Option<&str>) -> Result<PathBuf, String> {
    if let Some(folder) = folder {
        return steam::executable(Path::new(folder));
    }
    if let Ok(path) = steam::executable(&place.game()) {
        return Ok(path);
    }
    match steam.games().as_slice() {
        [] => Err("No encuentro WoW: Forever. Indica su carpeta con --game".into()),
        [folder] => steam::executable(folder),
        several => Err(format!(
            "Hay varias instalaciones. Elige una con --game:\n{}",
            several.iter().map(|path| format!("  {}", path.display())).collect::<Vec<_>>().join("\n")
        )),
    }
}

pub fn message(error: Error) -> String {
    match error {
        Error::Paused => "En pausa".into(),
        Error::Failed(message) => message,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_cards_and_drives() {
        let mounts = b"/dev/nvme0n1p8 /home ext4 rw 0 0\n\
            /dev/mmcblk0p1 /run/media/deck/My\\040Card ext4 rw,noatime 0 0\n\
            /dev/sda1 /run/media/deck/usb exfat rw 0 0\n\
            /dev/sdb1 /run/media/deck/old iso9660 ro 0 0\n";
        assert_eq!(
            removable(mounts),
            [
                ("microSD".into(), PathBuf::from("/run/media/deck/My Card")),
                ("Disco externo".into(), PathBuf::from("/run/media/deck/usb"))
            ]
        );
    }
}
