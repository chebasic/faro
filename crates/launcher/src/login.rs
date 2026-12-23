//! Signs in on Battle.net's page in a Chromium of its own, and reads the address
//! it ends at from the browser's debugging port. Faro never touches the page,
//! so it never sees the password.

use crate::session::private_folder;
use faro_ticket::{wipe, Ticket};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

/// How often to look at where the browser is.
const LOOK: Duration = Duration::from_millis(300);
/// For the browser to open its port, and to leave once asked.
const START: Duration = Duration::from_secs(60);
const LEAVE: Duration = Duration::from_secs(5);
/// Browsers that speak Chromium's debugging protocol, as Flatpak names them.
const FLATPAKS: [&str; 4] = ["org.chromium.Chromium", "com.google.Chrome", "com.brave.Browser", "com.microsoft.Edge"];
const PROGRAMS: [&str; 3] = ["chromium", "google-chrome-stable", "brave"];
const CALLBACK: &str = "\"url\": \"http://localhost:0";

pub struct Browser {
    pub program: PathBuf,
    /// The Flatpak application, when `program` is `flatpak`.
    pub flatpak: Option<&'static str>,
}

impl Browser {
    pub fn find(home: &Path) -> Option<Self> {
        let installed = [home.join(".local/share/flatpak/app"), "/var/lib/flatpak/app".into()];
        if let Some(id) = FLATPAKS.into_iter().find(|id| installed.iter().any(|apps| apps.join(id).is_dir())) {
            return Some(Self { program: "flatpak".into(), flatpak: Some(id) });
        }
        let path = std::env::var_os("PATH")?;
        let program = PROGRAMS.iter().flat_map(|name| std::env::split_paths(&path).map(move |folder| folder.join(name)));
        program.into_iter().find(|program| program.is_file()).map(|program| Self { program, flatpak: None })
    }

    fn command(&self, profile: &Path, url: &str) -> Command {
        let argument = |name: &str, value: &std::ffi::OsStr| {
            let mut whole = OsString::from(name);
            whole.push(value);
            whole
        };
        let mut command = Command::new(&self.program);
        if let Some(id) = self.flatpak {
            // Its sandbox must reach the profile, where it writes the port.
            command.arg("run").arg(argument("--filesystem=", profile.as_os_str())).arg(id);
        }
        command
            .arg(argument("--user-data-dir=", profile.as_os_str()))
            .args([
                // Any free port, only on this machine.
                "--remote-debugging-port=0",
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-background-mode",
                // The profile is erased afterwards: no wallet to ask for.
                "--password-store=basic",
                "--start-maximized",
            ])
            .arg(format!("--app={url}"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        command
    }
}

/// Opens `url` and waits for the sign-in to end. `None` when `stop` was set or
/// the window was closed first. The profile, with its cookies and anything the
/// browser may have kept, is erased either way.
pub fn sign_in(browser: &Browser, profile: &Path, url: &str, stop: &AtomicBool) -> Result<Option<Ticket>, String> {
    erase(profile)?;
    private_folder(profile)?;
    let mut child = browser
        .command(profile, url)
        .spawn()
        .map_err(|error| format!("No puedo abrir el navegador: {error}"))?;
    let agent = ureq::Agent::config_builder()
        .proxy(None)
        .timeout_global(Some(Duration::from_secs(5)))
        .build()
        .new_agent();
    let result = watch(&mut child, &agent, profile, stop);
    leave(&mut child, &agent, profile);
    erase(profile)?;
    result
}

pub fn erase(profile: &Path) -> Result<(), String> {
    match fs::remove_dir_all(profile) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            Err(format!("No puedo borrar los datos del navegador: {error}"))
        }
        _ => Ok(()),
    }
}

/// Where the browser's debugging server listens, once it does.
fn server(profile: &Path) -> Option<String> {
    let text = fs::read_to_string(profile.join("DevToolsActivePort")).ok()?;
    let port: u16 = text.lines().next()?.parse().ok()?;
    Some(format!("http://127.0.0.1:{port}/json"))
}

fn list(agent: &ureq::Agent, server: &str) -> Option<String> {
    agent.get(format!("{server}/list")).call().ok()?.body_mut().read_to_string().ok()
}

/// The ticket, if one of the pages listed has reached the final address.
fn ticket(pages: &str) -> Option<Ticket> {
    pages.match_indices(CALLBACK).find_map(|(at, _)| {
        let address = &pages[at + "\"url\": \"".len()..];
        Ticket::from_callback(&address[..address.find('"')?])
    })
}

fn watch(child: &mut Child, agent: &ureq::Agent, profile: &Path, stop: &AtomicBool) -> Result<Option<Ticket>, String> {
    let started = Instant::now();
    let mut opened = false;
    while !stop.load(Ordering::Relaxed) {
        if let Some(mut pages) = server(profile).and_then(|server| list(agent, &server)) {
            opened = true;
            let found = ticket(&pages);
            wipe(unsafe { pages.as_bytes_mut() });
            if found.is_some() {
                return Ok(found);
            }
        }
        if !matches!(child.try_wait(), Ok(None)) {
            return if opened { Ok(None) } else { Err("El navegador se ha cerrado nada más abrirse".into()) };
        }
        if !opened && started.elapsed() > START {
            return Err("El navegador no responde".into());
        }
        thread::sleep(LOOK);
    }
    Ok(None)
}

/// Closes every window, which ends the browser; kills it if it stays.
fn leave(child: &mut Child, agent: &ureq::Agent, profile: &Path) {
    if let Some(server) = server(profile) {
        let pages = list(agent, &server).unwrap_or_default();
        for line in pages.lines() {
            if let Some(id) = line.trim().strip_prefix("\"id\": \"").and_then(|rest| rest.split('"').next()) {
                let _ = agent.get(format!("{server}/close/{id}")).call();
            }
        }
        let deadline = Instant::now() + LEAVE;
        while matches!(child.try_wait(), Ok(None)) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(50));
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{browser, Folder, SAMPLE};

    #[test]
    fn brings_back_the_ticket_and_leaves_no_profile() {
        let folder = Folder::new();
        let fake = browser(&folder, &format!("http://localhost:0/?ST={SAMPLE}"));
        let profile = folder.path().join("profile");
        let found = sign_in(&fake, &profile, "https://example.invalid", &AtomicBool::new(false)).unwrap();
        assert!(found == Ticket::parse(SAMPLE));
        assert!(folder.path().join("closed").exists());
        assert!(!profile.exists());
    }

    #[test]
    fn stops_when_asked_and_ignores_other_pages() {
        let folder = Folder::new();
        let fake = browser(&folder, &format!("https://evil.example/?ST={SAMPLE}"));
        let profile = folder.path().join("profile");
        let stop = AtomicBool::new(false);
        thread::scope(|scope| {
            let signing = scope.spawn(|| sign_in(&fake, &profile, "https://example.invalid", &stop));
            thread::sleep(LOOK * 3);
            assert!(!signing.is_finished());
            stop.store(true, Ordering::Relaxed);
            assert!(signing.join().unwrap().unwrap().is_none());
        });
        assert!(!profile.exists());
    }

    #[test]
    fn says_when_the_browser_does_not_open() {
        let folder = Folder::new();
        let fake = Browser { program: crate::testing::script(&folder, "broken", "exit 1"), flatpak: None };
        let result = sign_in(&fake, &folder.path().join("profile"), "x", &AtomicBool::new(false));
        assert!(result.unwrap_err().contains("nada más abrirse"));
    }
}
