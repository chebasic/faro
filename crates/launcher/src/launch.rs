//! Hands the ticket to the game and starts it under Proton.

use crate::steam::{Proton, Runtime};
use faro_ticket::{wipe, Request, OK};
use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};

/// How Battle.net itself starts Forever, as Waypoint and Scuffle document it.
const GAME_ARGUMENTS: [&str; 3] = ["-launcherlogin", "-uid", "wowf"];

pub struct Launcher<'a> {
    pub proton: &'a Proton,
    /// Steam's own folder, which Proton asks for.
    pub steam: &'a Path,
    /// Proton's data folder. The Wine prefix is `pfx` inside it.
    pub data: &'a Path,
    pub bridge: &'a Path,
    pub game: &'a Path,
}

impl Launcher<'_> {
    /// Creates the Wine prefix on first use.
    pub fn prepare(&self) -> Result<(), String> {
        if self.prefix().join("system.reg").is_file() {
            return Ok(());
        }
        let status = self.proton_command("run", &["c:\\windows\\system32\\cmd.exe".into(), "/c".into(), "exit".into()])?
            .stdin(Stdio::null())
            .status()
            .map_err(|error| format!("No puedo ejecutar Proton: {error}"))?;
        // Its server writes the registry as it ends.
        self.settle()?;
        if self.prefix().join("system.reg").is_file() {
            Ok(())
        } else {
            Err(format!("Proton no ha podido crear su carpeta de Windows ({status})"))
        }
    }

    /// Sends one request to the bridge. It runs with Proton's Wine directly,
    /// since Proton's own wrapper does not pass stdin on.
    pub fn ask_bridge(&self, request: &Request) -> Result<(), String> {
        let mut child = self
            .wine_command("wine")?
            .arg(self.bridge)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| format!("No puedo ejecutar Wine: {error}"))?;
        let mut bytes = request.encode();
        let sent = child.stdin.take().map(|mut input| input.write_all(&bytes));
        wipe(&mut bytes);
        let output = child.wait_with_output().map_err(|error| format!("El puente ha fallado: {error}"))?;
        // The game runs in a container with a Wine server of its own, which
        // reads the registry from disk. So this one must have saved it.
        self.settle()?;
        let answer = String::from_utf8_lossy(&output.stdout);
        let answer = answer.lines().map(str::trim).find(|line| line.starts_with("faro-bridge:"));
        match (answer, sent) {
            (Some(OK), Some(Ok(()))) if output.status.success() => Ok(()),
            (Some(reason), _) if reason != OK => Err(format!("El puente ha fallado: {reason}")),
            _ => Err(format!("El puente no ha respondido ({})", output.status)),
        }
    }

    /// Runs the game until it closes.
    pub fn play(&self) -> Result<ExitStatus, String> {
        let mut arguments = vec![OsString::from(self.game)];
        arguments.extend(GAME_ARGUMENTS.map(OsString::from));
        let mut command = self.proton_command("waitforexitandrun", &arguments)?;
        if let Some(folder) = self.game.parent() {
            command.current_dir(folder);
        }
        command.stdin(Stdio::null()).status().map_err(|error| format!("No puedo ejecutar Proton: {error}"))
    }

    fn prefix(&self) -> PathBuf {
        self.data.join("pfx")
    }

    fn proton_command(&self, verb: &str, arguments: &[OsString]) -> Result<Command, String> {
        let program = self.proton.path.join("proton");
        let mut command = match &self.proton.runtime {
            Runtime::NotNeeded => Command::new(program),
            Runtime::Found(entry) => {
                let mut command = Command::new(entry);
                command.arg(format!("--verb={verb}")).arg("--").arg(program);
                command
            }
            Runtime::Missing(app) => {
                return Err(format!("{} necesita un componente de Steam que falta. Instálalo con: steam steam://install/{app}", self.proton.name));
            }
        };
        // `_forever_` and the shared `Data` sit side by side, so the container
        // must see the folder above both, also on a microSD card.
        let root = self.game.parent().and_then(Path::parent).unwrap_or(self.game);
        command
            .arg(verb)
            .args(arguments)
            .env("STEAM_COMPAT_DATA_PATH", self.data)
            .env("STEAM_COMPAT_CLIENT_INSTALL_PATH", self.steam)
            .env("STEAM_COMPAT_INSTALL_PATH", root)
            .env("STEAM_COMPAT_MOUNTS", root);
        Ok(command)
    }

    fn wine_command(&self, name: &str) -> Result<Command, String> {
        let program = self.proton.binary(name).ok_or_else(|| format!("{} no incluye {name}", self.proton.name))?;
        let mut command = Command::new(program);
        // Steam's overlay and libraries are meant for games, not for this.
        command
            .env_remove("LD_PRELOAD")
            .env_remove("LD_LIBRARY_PATH")
            .env("WINEPREFIX", self.prefix())
            .env("WINEDEBUG", "-all");
        Ok(command)
    }

    /// Waits until the prefix's Wine server has saved everything and ended.
    fn settle(&self) -> Result<(), String> {
        self.wine_command("wineserver")?
            .arg("-w")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(drop)
            .map_err(|error| format!("No puedo esperar a Wine: {error}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{script, Folder};
    use faro_ticket::{Region, Ticket};
    use std::fs;

    const SAMPLE: &str = "EU-0123456789abcdef0123456789abcdef-123456";

    struct Stage {
        folder: Folder,
        proton: Proton,
    }

    /// A Proton made of scripts that record how they were called.
    fn stage(wine: &str) -> Stage {
        let folder = Folder::new();
        let root = folder.path().to_owned();
        let log = root.join("log");
        fs::create_dir_all(root.join("files/bin")).unwrap();
        fs::create_dir_all(root.join("wow/_forever_")).unwrap();
        fs::create_dir_all(root.join("data")).unwrap();
        fs::write(root.join("wow/_forever_/Wow.exe"), "").unwrap();
        script(&folder, "files/bin/wine", &format!("printf '%s\\n' \"wine $*\" >> '{}'\n{wine}", log.display()));
        script(&folder, "files/bin/wineserver", &format!("printf '%s\\n' \"wineserver $*\" >> '{}'", log.display()));
        script(&folder, "proton", &format!(
            "printf '%s\\n' \"proton $*\" >> '{}'\nmkdir -p \"$STEAM_COMPAT_DATA_PATH/pfx\"\ntouch \"$STEAM_COMPAT_DATA_PATH/pfx/system.reg\"",
            log.display()
        ));
        let entry = script(&folder, "entry", "shift 2\nexec \"$@\"");
        let proton = Proton { name: "Test".into(), path: root, runtime: Runtime::Found(entry) };
        Stage { folder, proton }
    }

    fn with<T>(stage: &Stage, act: impl FnOnce(Launcher) -> T) -> T {
        let root = stage.folder.path();
        act(Launcher {
            proton: &stage.proton,
            steam: root,
            data: &root.join("data"),
            bridge: &root.join("faro-bridge.exe"),
            game: &root.join("wow/_forever_/Wow.exe"),
        })
    }

    #[test]
    fn hands_over_the_ticket_before_the_game_starts() {
        let stage = stage(&format!("cat > \"$WINEPREFIX/received\"\necho '{OK}'"));
        with(&stage, |launcher| {
            launcher.prepare().unwrap();
            let request = Request::Store(Ticket::parse(SAMPLE).unwrap(), Region::Eu);
            launcher.ask_bridge(&request).unwrap();
            assert!(launcher.play().unwrap().success());
            assert_eq!(fs::read(launcher.prefix().join("received")).unwrap(), request.encode());
        });
        let log = fs::read_to_string(stage.folder.path().join("log")).unwrap();
        let steps: Vec<_> = log.lines().collect();
        assert_eq!(steps.len(), 5, "{log}");
        assert!(steps[0].starts_with("proton run ") && steps[1] == "wineserver -w");
        assert!(steps[2].ends_with("faro-bridge.exe") && steps[3] == "wineserver -w");
        assert!(steps[4].starts_with("proton waitforexitandrun ") && steps[4].ends_with("Wow.exe -launcherlogin -uid wowf"));
        assert!(!log.contains("0123456789"), "the ticket reached a command line");
    }

    #[test]
    fn a_silent_or_failed_bridge_is_an_error() {
        for wine in ["cat > /dev/null", "cat > /dev/null; echo 'faro-bridge: no'; exit 1", "exit 0"] {
            let stage = stage(wine);
            assert!(with(&stage, |launcher| launcher.ask_bridge(&Request::Probe)).is_err(), "{wine}");
        }
    }

    #[test]
    fn a_missing_runtime_names_what_to_install() {
        let mut stage = stage("");
        stage.proton.runtime = Runtime::Missing("1628350".into());
        assert!(with(&stage, |launcher| launcher.play()).unwrap_err().contains("steam://install/1628350"));
    }
}
