//! Finds what Steam already has on disk: Proton, its container runtime and
//! World of Warcraft: Forever. Nothing here writes or downloads.

use std::fs;
use std::path::{Path, PathBuf};

/// The game's folder and executable inside a World of Warcraft installation,
/// from Blizzard's product configuration for `wowf`.
const FLAVOR: &str = "_forever_";
const EXECUTABLE: &str = "Wow.exe";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proton {
    pub name: String,
    pub path: PathBuf,
    /// The container this build must run in. `None` when it asks for none.
    pub runtime: Runtime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Runtime {
    NotNeeded,
    Found(PathBuf),
    /// Required, but not installed: the Steam app id to install.
    Missing(String),
}

impl Proton {
    /// The build's own Wine program, `wine` or `wineserver`.
    pub fn binary(&self, name: &str) -> Option<PathBuf> {
        ["files/bin", "dist/bin"].iter().map(|dir| self.path.join(dir).join(name)).find(|p| p.is_file())
    }
}

pub struct Steam {
    pub root: PathBuf,
    pub libraries: Vec<PathBuf>,
}

impl Steam {
    pub fn find(home: &Path) -> Option<Self> {
        let root = [".local/share/Steam", ".steam/root", ".steam/steam"]
            .iter()
            .filter_map(|dir| home.join(dir).canonicalize().ok())
            .find(|dir| dir.join("steamapps").is_dir())?;
        let mut libraries = vec![root.clone()];
        let list = fs::read_to_string(root.join("steamapps/libraryfolders.vdf")).unwrap_or_default();
        for path in values(&list, "path") {
            if let Ok(path) = Path::new(&path).canonicalize() {
                if !libraries.contains(&path) {
                    libraries.push(path);
                }
            }
        }
        Some(Self { root, libraries })
    }

    /// Every usable Proton build, the preferred one first.
    pub fn protons(&self) -> Vec<Proton> {
        let mut folders = vec![self.root.join("compatibilitytools.d")];
        folders.extend(self.libraries.iter().map(|library| library.join("steamapps/common")));
        let mut found: Vec<Proton> = folders
            .iter()
            .filter_map(|folder| fs::read_dir(folder).ok())
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let path = entry.path();
                let name = entry.file_name().into_string().ok()?;
                let manifest = fs::read_to_string(path.join("toolmanifest.vdf")).ok()?;
                let proton = Proton { name, runtime: self.runtime(&manifest), path };
                (proton.path.join("proton").is_file() && proton.binary("wine").is_some()).then_some(proton)
            })
            .collect();
        found.sort_by_key(|proton| std::cmp::Reverse(rank(&proton.name)));
        found
    }

    /// The runtime a tool names by app id. Steam's own manifest says which
    /// folder holds it, so a new runtime needs no change here.
    fn runtime(&self, manifest: &str) -> Runtime {
        let Some(app) = values(manifest, "require_tool_appid").into_iter().next() else {
            return Runtime::NotNeeded;
        };
        if app.is_empty() || !app.bytes().all(|b| b.is_ascii_digit()) {
            return Runtime::Missing(app);
        }
        for library in &self.libraries {
            let steamapps = library.join("steamapps");
            let Ok(text) = fs::read_to_string(steamapps.join(format!("appmanifest_{app}.acf"))) else { continue };
            let Some(folder) = values(&text, "installdir").into_iter().next() else { continue };
            let entry = steamapps.join("common").join(folder).join("_v2-entry-point");
            if entry.is_file() {
                return Runtime::Found(entry);
            }
        }
        Runtime::Missing(app)
    }

    /// Installations made by the Battle.net app inside a Steam prefix.
    pub fn games(&self) -> Vec<PathBuf> {
        let mut found = Vec::new();
        for library in &self.libraries {
            for prefix in fs::read_dir(library.join("steamapps/compatdata")).into_iter().flatten().flatten() {
                for programs in ["Program Files (x86)", "Program Files"] {
                    let folder = prefix.path().join("pfx/drive_c").join(programs).join("World of Warcraft");
                    if executable(&folder).is_ok() {
                        found.push(folder);
                    }
                }
            }
        }
        found
    }
}

/// Forever's executable in a World of Warcraft folder. The `_forever_` folder
/// itself is accepted too.
pub fn executable(folder: &Path) -> Result<PathBuf, String> {
    let inside = if folder.ends_with(FLAVOR) { folder.to_owned() } else { folder.join(FLAVOR) };
    let path = inside.join(EXECUTABLE);
    if !path.is_file() {
        return Err(format!("No encuentro {FLAVOR}/{EXECUTABLE} en {}", folder.display()));
    }
    path.canonicalize().map_err(|error| format!("No puedo abrir {}: {error}", path.display()))
}

/// Experimental first, as it gets fixes for new games soonest, then Valve's
/// numbered releases from new to old, then community builds.
fn rank(name: &str) -> (u8, u32, u32) {
    if name.contains("Experimental") {
        return (3, 0, 0);
    }
    match name.strip_prefix("Proton ") {
        Some(version) if version.starts_with(|c: char| c.is_ascii_digit()) => {
            let mut numbers = version.split(|c: char| !c.is_ascii_digit()).map(|n| n.parse().unwrap_or(0));
            (2, numbers.next().unwrap_or(0), numbers.next().unwrap_or(0))
        }
        _ => (1, 0, 0),
    }
}

/// All values of a key in Valve's text format, at any depth.
fn values(text: &str, key: &str) -> Vec<String> {
    let mut found = Vec::new();
    for line in text.lines() {
        let strings = quoted(line);
        if let [name, value] = strings.as_slice() {
            if name.eq_ignore_ascii_case(key) {
                found.push(value.clone());
            }
        }
    }
    found
}

fn quoted(line: &str) -> Vec<String> {
    let (mut strings, mut current) = (Vec::new(), None::<String>);
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match (c, &mut current) {
            ('"', Some(_)) => strings.extend(current.take()),
            ('"', None) => current = Some(String::new()),
            ('\\', Some(text)) => text.extend(chars.next()),
            (c, Some(text)) => text.push(c),
            ('/', None) => break, // a comment
            _ => {}
        }
    }
    strings
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;

    fn write(path: PathBuf, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn proton(common: &Path, name: &str, app: &str) {
        let manifest = format!("\"manifest\"\n{{\n  \"commandline\" \"/proton %verb%\"\n  \"require_tool_appid\" \"{app}\"\n}}");
        write(common.join(name).join("toolmanifest.vdf"), &manifest);
        write(common.join(name).join("proton"), "");
        write(common.join(name).join("files/bin/wine"), "");
    }

    #[test]
    fn finds_proton_and_its_runtime_across_libraries() {
        let home = Folder::new();
        let card = Folder::new();
        let root = home.path().join(".local/share/Steam/steamapps");
        let list = format!("\"libraryfolders\"\n{{\n \"1\"\n {{\n  \"path\"\t\"{}\"\n }}\n}}", card.path().display());
        write(root.join("libraryfolders.vdf"), &list);
        for name in ["Proton 9.0 (Beta)", "Proton 10.0", "Proton - Experimental"] {
            proton(&root.join("common"), name, "1628350");
        }
        proton(&home.path().join(".local/share/Steam/compatibilitytools.d"), "GE-Proton10-1", "999");
        let apps = card.path().join("steamapps");
        write(apps.join("appmanifest_1628350.acf"), "\"AppState\"\n{\n \"installdir\" \"SteamLinuxRuntime_sniper\"\n}");
        write(apps.join("common/SteamLinuxRuntime_sniper/_v2-entry-point"), "");

        let found = Steam::find(home.path()).unwrap().protons();
        let names: Vec<_> = found.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Proton - Experimental", "Proton 10.0", "Proton 9.0 (Beta)", "GE-Proton10-1"]);
        assert!(matches!(&found[0].runtime, Runtime::Found(path) if path.ends_with("SteamLinuxRuntime_sniper/_v2-entry-point")));
        assert_eq!(found[3].runtime, Runtime::Missing("999".into()));
    }

    #[test]
    fn accepts_the_game_or_flavor_folder() {
        let folder = Folder::new();
        assert!(executable(folder.path()).is_err());
        write(folder.path().join("_forever_/Wow.exe"), "");
        let found = executable(folder.path()).unwrap();
        assert_eq!(executable(&folder.path().join("_forever_")).unwrap(), found);
    }

    #[test]
    fn reads_escaped_values() {
        assert_eq!(values("\t\"path\"\t\t\"/a \\\"b\\\" \\\\c\"", "path"), ["/a \"b\" \\c"]);
        assert!(values("// \"path\" \"x\"", "path").is_empty());
    }
}
