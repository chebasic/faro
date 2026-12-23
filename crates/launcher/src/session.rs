//! Keeps the sign-in between launches: in the system keyring when it answers,
//! otherwise in a file only this user can read.

use faro_ticket::{wipe, Region, Ticket};
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// A locked keyring can wait forever for a prompt nobody sees in Game Mode.
const KEYRING_PATIENCE: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Keyring,
    File,
}

impl Place {
    pub fn describe(self) -> &'static str {
        match self {
            Self::Keyring => "el llavero del sistema",
            Self::File => "un archivo que solo puede leer tu usuario (sin cifrar)",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Info {
    pub region: Region,
    pub place: Place,
    /// Unix time of the sign-in.
    pub since: u64,
}

pub struct Sessions {
    folder: PathBuf,
    /// The keyring's command line tool. Replaced in tests.
    keyring: PathBuf,
}

impl Sessions {
    pub fn new(folder: PathBuf) -> Self {
        Self { folder, keyring: "secret-tool".into() }
    }

    pub fn save(&self, ticket: &Ticket, region: Region) -> Result<Info, String> {
        private_folder(&self.folder)?;
        self.forget()?;
        let place = if self.keyring_keeps("ticket", ticket.expose()) {
            Place::Keyring
        } else {
            // It may have kept a copy it could not hand back.
            let _ = self.ask_keyring(&["clear"], "ticket", None);
            private_file(&self.folder.join("ticket"), ticket.expose().as_bytes())?;
            Place::File
        };
        let info = Info { region, place, since: now() };
        let kind = if place == Place::Keyring { "keyring" } else { "file" };
        private_file(&self.folder.join("session"), format!("{}\n{kind}\n{}\n", region.code(), info.since).as_bytes())?;
        Ok(info)
    }

    pub fn info(&self) -> Option<Info> {
        let text = fs::read_to_string(self.folder.join("session")).ok()?;
        let mut lines = text.lines();
        Some(Info {
            region: Region::parse(lines.next()?)?,
            place: match lines.next()? {
                "keyring" => Place::Keyring,
                "file" => Place::File,
                _ => return None,
            },
            since: lines.next()?.parse().ok()?,
        })
    }

    pub fn load(&self) -> Result<(Ticket, Info), String> {
        let info = self.info().ok_or("No hay sesión guardada. Ejecuta: faro login")?;
        let mut secret = match info.place {
            Place::Keyring => self
                .ask_keyring(&["lookup"], "ticket", None)
                .ok_or("El llavero no responde o está bloqueado. Desbloquéalo o ejecuta: faro login")?,
            Place::File => fs::read(self.folder.join("ticket")).map_err(|e| format!("No puedo leer la sesión: {e}"))?,
        };
        let ticket = std::str::from_utf8(&secret).ok().and_then(|text| Ticket::parse(text.trim_end()));
        wipe(&mut secret);
        Ok((ticket.ok_or("La sesión guardada está dañada. Ejecuta: faro login")?, info))
    }

    /// Fails when a secret is still there, so a sign-out never lies.
    pub fn forget(&self) -> Result<(), String> {
        if self.info().is_some_and(|info| info.place == Place::Keyring) {
            let _ = self.ask_keyring(&["clear"], "ticket", None);
            // A lookup finds nothing both when it is gone and when the keyring
            // does not answer, so the keyring must also prove that it works.
            if self.ask_keyring(&["lookup"], "ticket", None).is_some() || !self.keyring_works() {
                return Err("El llavero no ha confirmado el borrado. Desbloquéalo y vuelve a intentarlo".into());
            }
        }
        for name in ["ticket", "session"] {
            match fs::remove_file(self.folder.join(name)) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    return Err(format!("No puedo borrar la sesión: {error}"));
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Whether the keyring works here, tried with a value that is no secret.
    pub fn keyring_works(&self) -> bool {
        let works = self.keyring_keeps("test", "faro");
        let _ = self.ask_keyring(&["clear"], "test", None);
        works
    }

    fn keyring_keeps(&self, name: &str, value: &str) -> bool {
        self.ask_keyring(&["store", "--label=Faro"], name, Some(value)).is_some()
            && self.ask_keyring(&["lookup"], name, None).is_some_and(|mut found| {
                let same = found.trim_ascii_end() == value.as_bytes();
                wipe(&mut found);
                same
            })
    }

    /// The tool's output, or `None` when it failed or did not answer in time.
    /// A value goes in through its stdin, never as an argument.
    fn ask_keyring(&self, action: &[&str], name: &str, value: Option<&str>) -> Option<Vec<u8>> {
        let mut child = Command::new(&self.keyring)
            .args(action)
            .args(["application", "faro", "entry", name])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let mut input = child.stdin.take()?;
        let sent = input.write_all(value.unwrap_or_default().as_bytes());
        drop(input);
        let deadline = Instant::now() + KEYRING_PATIENCE;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(20)),
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
            }
        };
        let mut output = Vec::new();
        child.stdout.take()?.read_to_end(&mut output).ok()?;
        (status.success() && (sent.is_ok() || value.is_none())).then_some(output)
    }
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_secs())
}

pub fn private_folder(path: &Path) -> Result<(), String> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .map_err(|error| format!("No puedo crear {}: {error}", path.display()))
}

/// Replaces a file in one step. It is private from the moment it exists.
fn private_file(path: &Path, data: &[u8]) -> Result<(), String> {
    let temporary = path.with_extension("new");
    let _ = fs::remove_file(&temporary);
    let write = || {
        let mut file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&temporary)?;
        file.write_all(data)?;
        file.sync_all()?;
        fs::rename(&temporary, path)
    };
    write().map_err(|error: std::io::Error| {
        let _ = fs::remove_file(&temporary);
        format!("No puedo guardar {}: {error}", path.display())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{script, Folder};
    use std::os::unix::fs::PermissionsExt;

    const SAMPLE: &str = "EU-0123456789abcdef0123456789abcdef-123456";

    fn sessions(folder: &Folder, keyring: PathBuf) -> Sessions {
        Sessions { folder: folder.path().join("session"), keyring }
    }

    /// Acts as secret-tool: the last argument names the entry.
    fn fake_keyring(folder: &Folder) -> PathBuf {
        let body = format!(
            "f='{}'/kept-$(eval echo \\${{$#}})\ncase $1 in\nstore) cat > \"$f\";;\nlookup) cat \"$f\";;\nclear) rm -f \"$f\";;\nesac",
            folder.path().display()
        );
        script(folder, "secret-tool", &body)
    }

    #[test]
    fn prefers_the_keyring_and_leaves_no_file() {
        let folder = Folder::new();
        let sessions = sessions(&folder, fake_keyring(&folder));
        let ticket = Ticket::parse(SAMPLE).unwrap();
        assert!(sessions.keyring_works());
        assert_eq!(sessions.save(&ticket, Region::Eu).unwrap().place, Place::Keyring);
        assert!(!folder.path().join("session/ticket").exists());
        assert!(sessions.load().unwrap().0 == ticket);
        sessions.forget().unwrap();
        assert!(!folder.path().join("kept-ticket").exists());
        assert!(sessions.load().is_err());
    }

    #[test]
    fn falls_back_to_a_private_file() {
        let folder = Folder::new();
        let sessions = sessions(&folder, folder.path().join("missing"));
        let ticket = Ticket::parse(SAMPLE).unwrap();
        let info = sessions.save(&ticket, Region::Us).unwrap();
        assert_eq!((info.place, info.region), (Place::File, Region::Us));
        for (name, mode) in [("session", 0o700), ("session/ticket", 0o600), ("session/session", 0o600)] {
            let found = fs::metadata(folder.path().join(name)).unwrap().permissions().mode();
            assert_eq!(found & 0o777, mode, "{name}");
        }
        assert!(sessions.load().unwrap().0 == ticket);
        sessions.forget().unwrap();
        assert!(!folder.path().join("session/ticket").exists());
    }

    #[test]
    fn a_failed_erase_is_reported() {
        let folder = Folder::new();
        let mut sessions = sessions(&folder, fake_keyring(&folder));
        sessions.save(&Ticket::parse(SAMPLE).unwrap(), Region::Eu).unwrap();
        sessions.keyring = folder.path().join("missing");
        assert!(sessions.forget().is_err());
        assert!(sessions.info().is_some());
    }
}
