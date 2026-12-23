//! Faro from a terminal: installs WoW: Forever, signs in on Battle.net's page,
//! hands the ticket to the game and measures how long a sign-in lasts.

mod launch;
mod session;
mod steam;
#[cfg(test)]
mod testing;

use faro_api::{Phase, Progress};
use faro_engine::{Choice, Error, Installation, Pause, Server, Status, Work};
use faro_ticket::{wipe, Region, Request, Ticket};
use launch::Launcher;
use session::{now, private_folder, Sessions};
use std::fs::{self, OpenOptions};
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use steam::{Proton, Runtime, Steam};

const HELP: &str = "\
Faro, prueba técnica

  faro doctor  [--game CARPETA]                    comprueba la consola, sin cambiar nada
  faro install [--game CARPETA] [--language esES] [--region eu|us|kr] [--high-res si]
                                                   instala WoW: Forever, o sigue si se cortó
  faro update  [--game CARPETA]                    actualiza el juego
  faro verify  [--game CARPETA]                    revisa y repara el juego
  faro login  [--region eu|us|kr]                  inicia sesión en la página de Battle.net
  faro play   [--game CARPETA] [--proton NOMBRE]   abre WoW: Forever
  faro status                                      muestra la sesión y los arranques
  faro logout                                      borra la sesión guardada";

type Outcome<T = ()> = Result<T, String>;

fn main() -> ExitCode {
    match run(std::env::args().skip(1).collect()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("Error: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run(arguments: Vec<String>) -> Outcome {
    let (command, options) = arguments.split_first().ok_or(HELP)?;
    let allowed: &[&str] = match command.as_str() {
        "doctor" | "update" | "verify" => &["--game"],
        "install" => &["--game", "--language", "--region", "--high-res"],
        "login" => &["--region"],
        "play" => &["--game", "--proton"],
        "status" | "logout" => &[],
        _ => return Err(HELP.into()),
    };
    let options = Options::parse(options, allowed)?;
    let place = Place::find()?;
    match command.as_str() {
        "doctor" => doctor(&place, &options),
        "install" | "update" | "verify" => install(&place, &options, command),
        "login" => login(&place, &options),
        "play" => play(&place, &options),
        "status" => status(&place),
        _ => logout(&place),
    }
}

struct Options(Vec<(String, String)>);

impl Options {
    fn parse(arguments: &[String], allowed: &[&str]) -> Outcome<Self> {
        let mut found: Vec<(String, String)> = Vec::new();
        for pair in arguments.chunks(2) {
            let [name, value] = pair else { return Err(format!("Falta el valor de {}\n\n{HELP}", pair[0])) };
            if !allowed.contains(&name.as_str()) || found.iter().any(|(known, _)| known == name) {
                return Err(format!("Opción no válida: {name}\n\n{HELP}"));
            }
            found.push((name.clone(), value.clone()));
        }
        Ok(Self(found))
    }

    fn get(&self, name: &str) -> Option<&str> {
        self.0.iter().find(|(known, _)| known == name).map(|(_, value)| value.as_str())
    }
}

struct Place {
    home: PathBuf,
    data: PathBuf,
}

impl Place {
    fn find() -> Outcome<Self> {
        let folder = |name| std::env::var_os(name).map(PathBuf::from).filter(|path| path.is_absolute());
        let home = folder("HOME").ok_or("HOME no está definido")?;
        let data = folder("XDG_DATA_HOME").unwrap_or_else(|| home.join(".local/share")).join("faro");
        Ok(Self { home, data })
    }

    fn sessions(&self) -> Sessions {
        Sessions::new(self.data.join("session"))
    }

    /// Where Faro installs the game unless told otherwise.
    fn game(&self) -> PathBuf {
        self.home.join("Games/WoW Forever")
    }

    fn history(&self) -> PathBuf {
        self.data.join("launches.tsv")
    }
}

fn bridge() -> Outcome<PathBuf> {
    let program = std::env::current_exe().and_then(|path| path.canonicalize()).map_err(|error| error.to_string())?;
    let path = program.with_file_name("faro-bridge.exe");
    if path.is_file() { Ok(path) } else { Err("Falta faro-bridge.exe. Debe estar junto a faro".into()) }
}

fn game(place: &Place, steam: &Steam, options: &Options) -> Outcome<PathBuf> {
    if let Some(folder) = options.get("--game") {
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

fn doctor(place: &Place, options: &Options) -> Outcome {
    let line = |name: &str, value: String| println!("{name:<12} {value}");
    let model = fs::read_to_string("/sys/class/dmi/id/product_name").unwrap_or_default();
    line("Equipo", match model.trim() {
        "Jupiter" => "Steam Deck LCD".into(),
        "Galileo" => "Steam Deck OLED".into(),
        "" => "desconocido".into(),
        other => other.into(),
    });
    let game_mode = std::env::var_os("GAMESCOPE_WAYLAND_DISPLAY").is_some();
    line("Modo", if game_mode { "Juego" } else { "Escritorio" }.into());
    line("Puente", bridge().map_or_else(|error| error, |_| "correcto".into()));
    line("Llavero", if place.sessions().keyring_works() {
        "funciona".into()
    } else {
        format!("no disponible: la sesión irá a {}", session::Place::File.describe())
    });
    let Some(steam) = Steam::find(&place.home) else {
        line("Steam", "no encontrado".into());
        return Ok(());
    };
    line("Steam", steam.root.display().to_string());
    let protons = steam.protons();
    if protons.is_empty() {
        line("Proton", "ninguno. Instala Proton Experimental desde Steam".into());
    }
    for Proton { name, runtime, .. } in protons {
        line("Proton", match runtime {
            Runtime::Missing(app) => format!("{name} (falta el componente de Steam {app})"),
            _ => name,
        });
    }
    line("Forever", game(place, &steam, options).map_or_else(|error| error, |path| path.display().to_string()));
    Ok(())
}

fn message(error: Error) -> String {
    match error {
        Error::Paused => "En pausa".into(),
        Error::Failed(message) => message,
    }
}

fn install(place: &Place, options: &Options, command: &str) -> Outcome {
    let folder = options.get("--game").map_or_else(|| place.game(), PathBuf::from);
    let folder = std::path::absolute(folder).map_err(|error| error.to_string())?;
    let (installation, server) = (Installation::new(&folder), Server::default());
    let status = installation.status().map_err(message)?;
    let work = match (command, status) {
        ("verify", _) => Work::Verify,
        (_, Status::Unfinished(_)) => Work::Resume,
        ("install", Status::NotInstalled) => Work::Install(Choice {
            region: options.get("--region").unwrap_or("eu").into(),
            language: options.get("--language").unwrap_or("esES").into(),
            high_res: options.get("--high-res") == Some("si"),
        }),
        (_, Status::NotInstalled) => return Err(format!("El juego no está instalado en {}", folder.display())),
        (_, Status::Installed(installed)) => match installation.update(&server).map_err(message)? {
            Some(release) => {
                println!("Hay una versión nueva: {}", release.version);
                Work::Update
            }
            None => {
                println!("WoW: Forever {} ya está al día.", installed.version);
                return Ok(());
            }
        },
    };
    println!("Carpeta: {}\nPuedes cortar con Ctrl+C y seguir después con el mismo comando.", folder.display());
    let terminal = io::stdout().is_terminal();
    let mut last = None;
    let mut show = |progress: Progress| {
        let percent = (progress.done * 100).checked_div(progress.total).unwrap_or(0);
        if !terminal && last == Some((progress.phase, percent)) {
            return;
        }
        last = Some((progress.phase, percent));
        let phase = match progress.phase {
            Phase::Preparing => "Preparando",
            Phase::Downloading => "Descargando",
            Phase::Verifying => "Comprobando",
            Phase::Finishing => "Terminando",
        };
        let gigabytes = |bytes: u64| bytes as f64 / 1e9;
        let line = format!(
            "{phase:<12}{percent:>3} %  {:.2} de {:.2} GB  {:.1} MB/s",
            gigabytes(progress.done),
            gigabytes(progress.total),
            progress.bytes_per_second as f64 / 1e6
        );
        if terminal { print!("\r{line}\x1b[K") } else { println!("{line}") }
        let _ = io::stdout().flush();
    };
    let result = installation.run(work, &server, &Pause::default(), &mut show);
    if terminal {
        println!();
    }
    println!("WoW: Forever {} está listo.", result.map_err(message)?.version);
    Ok(())
}

fn login(place: &Place, options: &Options) -> Outcome {
    let name = options.get("--region").unwrap_or("eu");
    let region = Region::parse(name).ok_or_else(|| format!("Región no válida: {name}"))?;
    let url = region.login_url();
    println!(
        "Se abre la página oficial de Battle.net en tu navegador:\n  {url}\n\n\
         1. Inicia sesión como siempre. Faro no ve tu contraseña.\n\
         2. Al terminar, el navegador dirá que no puede abrir localhost. Es normal.\n\
         3. Copia la dirección completa de esa página y pégala aquí.\n\n\
         Esa dirección da acceso a tu cuenta: no la compartas con nadie.\n"
    );
    let opened = Command::new("xdg-open").arg(&url).stdout(Stdio::null()).stderr(Stdio::null()).status();
    if !opened.is_ok_and(|status| status.success()) {
        println!("No he podido abrir el navegador. Abre tú la dirección de arriba.\n");
    }
    let mut address = hidden_line("Dirección (no se muestra al pegar): ")?;
    let ticket = Ticket::from_callback(&address);
    wipe(unsafe { address.as_bytes_mut() });
    let ticket = ticket.ok_or("Esa no es la dirección final. Debe empezar por http://localhost:0/?ST=")?;
    let info = place.sessions().save(&ticket, region)?;
    println!("Sesión guardada en {}.", info.place.describe());
    println!("Copia ahora cualquier otro texto, para que la dirección no quede en el portapapeles.");
    Ok(())
}

/// Reads one line without showing it.
fn hidden_line(prompt: &str) -> Outcome<String> {
    /// Shows typing again however the read ends.
    struct Echo(bool);
    impl Drop for Echo {
        fn drop(&mut self) {
            if self.0 {
                let _ = Command::new("stty").arg("echo").status();
                println!();
            }
        }
    }
    let terminal = io::stdin().is_terminal();
    if terminal && !Command::new("stty").arg("-echo").status().is_ok_and(|status| status.success()) {
        return Err("No puedo ocultar lo que se escribe en esta terminal".into());
    }
    let _echo = Echo(terminal);
    print!("{prompt}");
    io::stdout().flush().map_err(|error| error.to_string())?;
    let mut line = String::with_capacity(4096);
    io::stdin().read_line(&mut line).map_err(|error| format!("No puedo leer la dirección: {error}"))?;
    Ok(line)
}

fn play(place: &Place, options: &Options) -> Outcome {
    let steam = Steam::find(&place.home).ok_or("No encuentro Steam")?;
    let protons = steam.protons();
    let proton = match options.get("--proton") {
        Some(name) => protons.iter().find(|proton| proton.name == name),
        None => protons.iter().find(|proton| !matches!(proton.runtime, Runtime::Missing(_))).or(protons.first()),
    }
    .ok_or("No encuentro ese Proton. Mira los disponibles con: faro doctor")?;
    let (bridge, game) = (bridge()?, game(place, &steam, options)?);
    // Faro's own installations are not opened halfway through an update.
    let installation = Installation::new(game.parent().and_then(Path::parent).ok_or("Carpeta del juego no válida")?);
    let _in_use = match installation.status().map_err(message)? {
        Status::NotInstalled => None,
        Status::Unfinished(_) => return Err("La instalación no ha terminado. Sigue con: faro install".into()),
        Status::Installed(_) => Some(installation.lock().map_err(message)?),
    };
    let (ticket, info) = place.sessions().load()?;

    private_folder(&place.data)?;
    let lock = OpenOptions::new().create(true).append(true).open(place.data.join("lock")).map_err(|e| e.to_string())?;
    lock.try_lock().map_err(|_| "Faro ya tiene el juego abierto")?;
    let data = place.data.join("proton");
    private_folder(&data)?;

    let launcher = Launcher { proton, steam: &steam.root, data: &data, bridge: &bridge, game: &game };
    println!("Preparando {}…", proton.name);
    launcher.prepare()?;
    launcher.ask_bridge(&Request::Store(ticket, info.region))?;
    let started = now();
    let age = started.saturating_sub(info.since);
    println!("Abriendo WoW: Forever con una sesión de hace {}…", duration(age));
    let result = launcher.play();
    // Whatever happened, the ticket does not stay in the prefix.
    let cleared = launcher.ask_bridge(&Request::Clear);
    let played = now().saturating_sub(started);
    let status = result?;
    println!("El juego se ha cerrado tras {} ({status}).", duration(played));
    let entered = if io::stdin().is_terminal() { ask("¿Ha entrado sin pedirte la contraseña? [s/n] ") } else { None };
    record(&place.history(), started, age, played, entered)?;
    cleared.map_err(|error| format!("La sesión no se ha borrado de Wine: {error}"))
}

fn ask(question: &str) -> Option<bool> {
    print!("{question}");
    io::stdout().flush().ok()?;
    let mut line = String::new();
    io::stdin().read_line(&mut line).ok()?;
    match line.trim().to_lowercase().as_str() {
        "s" | "si" | "sí" => Some(true),
        "n" | "no" => Some(false),
        _ => None,
    }
}

/// Times and an answer only. Nothing here identifies the account.
fn record(path: &Path, started: u64, age: u64, played: u64, entered: Option<bool>) -> Outcome {
    let entered = entered.map_or("?", |yes| if yes { "si" } else { "no" });
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .and_then(|mut file| writeln!(file, "{started}\t{age}\t{played}\t{entered}"))
        .map_err(|error| format!("No puedo guardar el resultado: {error}"))
}

fn status(place: &Place) -> Outcome {
    match place.sessions().info() {
        Some(info) => println!(
            "Sesión {} de hace {}, en {}.",
            info.region.code(),
            duration(now().saturating_sub(info.since)),
            info.place.describe()
        ),
        None => println!("No hay sesión guardada."),
    }
    let history = fs::read_to_string(place.history()).unwrap_or_default();
    for line in history.lines() {
        if let [_, age, played, entered] = line.split('\t').collect::<Vec<_>>().as_slice() {
            let time = |text: &str| text.parse().map_or_else(|_| "?".into(), duration);
            println!("  sesión de hace {:<10} jugado {:<10} entró sin contraseña: {entered}", time(age), time(played));
        }
    }
    Ok(())
}

fn logout(place: &Place) -> Outcome {
    place.sessions().forget()?;
    println!("Sesión borrada de Faro. Para cerrarla también en Battle.net, usa la página de tu cuenta.");
    Ok(())
}

fn duration(seconds: u64) -> String {
    match seconds {
        0..60 => format!("{seconds} s"),
        60..3600 => format!("{} min", seconds / 60),
        _ => format!("{} h {} min", seconds / 3600, seconds % 3600 / 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(text: &str) -> Vec<String> {
        text.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn options_are_strict() {
        let parse = |text| Options::parse(&words(text), &["--game", "--proton"]);
        assert_eq!(parse("--game /a").unwrap().get("--game"), Some("/a"));
        for bad in ["--game", "--region eu", "--game /a --game /b", "/a"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn durations_read_well() {
        assert_eq!([5, 125, 30_300].map(duration), ["5 s", "2 min", "8 h 25 min"]);
    }
}
