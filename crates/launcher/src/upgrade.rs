//! New versions of AFK itself, from its releases on GitHub. A new version is
//! downloaded, checked and left aside; it replaces the old one when AFK opens,
//! so that the programs of two versions are never in use at once.

use crate::place::Place;
use flate2::read::GzDecoder;
use ring::digest::{digest, SHA256};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const LATEST: &str = "https://api.github.com/repos/chebasic/faro/releases/latest";
const PACKAGE: &str = "afk.tar.gz";
/// The program that applies the update. It goes last: until it is replaced, an
/// update that was cut short is applied again.
const MAIN: &str = "afk-ui";
/// Names the version, in the folder of an update that is ready.
const MARK: &str = ".version";
/// No package is this large. More means something is wrong.
const LIMIT: u64 = 256 << 20;

type Outcome<T = ()> = Result<T, String>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub size: u64,
    url: String,
    sha256: String,
}

/// Where new versions are published.
#[derive(Clone)]
pub struct Source {
    agent: ureq::Agent,
    latest: String,
}

impl Default for Source {
    fn default() -> Self {
        Self::new(LATEST, true)
    }
}

impl Source {
    fn new(latest: &str, https_only: bool) -> Self {
        let agent = ureq::Agent::config_builder()
            .https_only(https_only)
            .http_status_as_error(false)
            .user_agent("afk")
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_recv_response(Some(Duration::from_secs(30)))
            .timeout_recv_body(Some(Duration::from_secs(600)))
            .build()
            .new_agent();
        Self { agent, latest: latest.into() }
    }

    #[cfg(test)]
    pub fn local(latest: &str) -> Self {
        Self::new(latest, false)
    }

    /// The published version, when it is newer than this one.
    pub fn newer(&self) -> Outcome<Option<Release>> {
        let mut response = self.agent.get(&self.latest).call().map_err(offline)?;
        match response.status().as_u16() {
            200 => {}
            // Nothing has been published yet.
            404 => return Ok(None),
            status => return Err(format!("GitHub responde {status}")),
        }
        let text = response.body_mut().read_to_string().map_err(offline)?;
        let release = read(&text)?;
        Ok(is_newer(&release.version, VERSION).then_some(release))
    }

    fn download(&self, release: &Release, tick: &mut dyn FnMut(u64)) -> Outcome<Vec<u8>> {
        if release.size > LIMIT {
            return Err("La versión nueva ocupa demasiado".into());
        }
        let response = self.agent.get(&release.url).call().map_err(offline)?;
        if response.status().as_u16() != 200 {
            return Err(format!("GitHub responde {}", response.status().as_u16()));
        }
        let mut body = response.into_body().into_reader().take(release.size + 1);
        let (mut data, mut block) = (Vec::new(), vec![0; 64 << 10]);
        loop {
            match body.read(&mut block).map_err(offline)? {
                0 => break,
                count => data.extend_from_slice(&block[..count]),
            }
            tick(data.len() as u64);
        }
        let sum: String = digest(&SHA256, &data).as_ref().iter().map(|byte| format!("{byte:02x}")).collect();
        if sum != release.sha256 {
            return Err("La descarga ha llegado dañada. Vuelve a intentarlo".into());
        }
        Ok(data)
    }

    /// Downloads a version and leaves it ready for [`apply`].
    pub fn fetch(&self, place: &Place, release: &Release, tick: &mut dyn FnMut(u64)) -> Outcome {
        let data = self.download(release, tick)?;
        let (ready, new) = (folder(place), place.data.join("upgrade.new"));
        remove(&new)?;
        let staged = unpack(&data, &new).and_then(|()| {
            runs(&new.join(MAIN), &release.version)?;
            write(&new.join(MARK), &mut release.version.as_bytes(), 0o644).map_err(disk)?;
            remove(&ready)?;
            fs::rename(&new, &ready).map_err(disk)
        });
        if staged.is_err() {
            let _ = remove(&new);
        }
        staged
    }
}

fn offline(error: impl std::fmt::Display) -> String {
    format!("No hay conexión con GitHub ({error})")
}

fn disk(error: io::Error) -> String {
    match error.kind() {
        io::ErrorKind::StorageFull => "No queda espacio para la versión nueva".into(),
        _ => format!("No puedo guardar la versión nueva: {error}"),
    }
}

/// GitHub's description of a release.
fn read(text: &str) -> Outcome<Release> {
    let json: serde_json::Value = serde_json::from_str(text).map_err(|_| "No entiendo la respuesta de GitHub")?;
    let found = || {
        let version = json["tag_name"].as_str()?.trim_start_matches('v');
        numbers(version)?;
        let package = json["assets"].as_array()?.iter().find(|asset| asset["name"] == PACKAGE)?;
        Some(Release {
            version: version.into(),
            size: package["size"].as_u64()?,
            url: package["browser_download_url"].as_str()?.into(),
            sha256: package["digest"].as_str()?.strip_prefix("sha256:")?.to_lowercase(),
        })
    };
    found().ok_or_else(|| "La versión publicada en GitHub está incompleta".into())
}

fn numbers(version: &str) -> Option<[u32; 3]> {
    let parts = version.split('.').map(|part| part.parse().ok()).collect::<Option<Vec<u32>>>()?;
    parts.try_into().ok()
}

fn is_newer(version: &str, than: &str) -> bool {
    numbers(version).is_some_and(|version| Some(version) > numbers(than))
}

/// The version that waits for AFK to open again.
fn folder(place: &Place) -> PathBuf {
    place.data.join("upgrade")
}

/// Only the copy that the installer made replaces itself: never a build, nor
/// the folder of a download.
pub fn supported(place: &Place) -> bool {
    let installed = place.data.join("app").canonicalize();
    installed.is_ok_and(|installed| Ok(installed) == place.programs.canonicalize().map_err(drop))
}

pub fn ready(place: &Place) -> Option<String> {
    let version = fs::read_to_string(folder(place).join(MARK)).ok()?;
    is_newer(&version, VERSION).then_some(version)
}

/// Puts in place the version that was left ready. `true` when there was one,
/// and this program is therefore the old one.
pub fn apply(place: &Place) -> Outcome<bool> {
    if !supported(place) {
        return Ok(false);
    }
    let from = folder(place);
    if ready(place).is_none() {
        // Already applied, or older than what was installed by hand.
        remove(&from)?;
        return Ok(false);
    }
    let mut names = Vec::new();
    for entry in fs::read_dir(&from).map_err(disk)? {
        let name = entry.map_err(disk)?.file_name();
        if name != MARK && name != MAIN {
            names.push(name);
        }
    }
    names.push(MAIN.into());
    for name in names {
        fs::rename(from.join(&name), place.programs.join(&name)).map_err(disk)?;
    }
    let _ = remove(&from);
    Ok(true)
}

fn remove(folder: &Path) -> Outcome {
    match fs::remove_dir_all(folder) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(disk(error)),
        _ => Ok(()),
    }
}

/// Takes the files of the package, which are all in its one folder.
fn unpack(data: &[u8], to: &Path) -> Outcome {
    fs::create_dir_all(to).map_err(disk)?;
    let mut package = tar::Archive::new(GzDecoder::new(data).take(LIMIT * 4));
    for entry in package.entries().map_err(disk)? {
        let mut entry = entry.map_err(disk)?;
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let path = entry.path().map_err(disk)?.into_owned();
        let parts: Vec<_> = path.components().filter(|part| *part != Component::CurDir).collect();
        let [Component::Normal(_), Component::Normal(name)] = parts[..] else {
            return Err("La versión nueva no tiene la forma esperada".into());
        };
        let mode = if entry.header().mode().map_err(disk)? & 0o111 != 0 { 0o755 } else { 0o644 };
        write(&to.join(name), &mut entry, mode).map_err(disk)?;
    }
    Ok(())
}

fn write(path: &Path, from: &mut dyn Read, mode: u32) -> io::Result<()> {
    let mut file = File::create(path)?;
    io::copy(from, &mut file)?;
    file.flush()?;
    file.set_permissions(fs::Permissions::from_mode(mode))?;
    file.sync_all()
}

/// A version that does not even start here must not replace one that does.
fn runs(program: &Path, version: &str) -> Outcome {
    let run = || Command::new(program).arg("--version").stdin(Stdio::null()).stderr(Stdio::null()).output();
    let mut output = run();
    for _ in 0..20 {
        // Another program that is just starting may still hold the file.
        if !output.as_ref().is_err_and(|error| error.kind() == io::ErrorKind::ExecutableFileBusy) {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
        output = run();
    }
    match output {
        Ok(output) if output.status.success() && output.stdout.trim_ascii() == format!("afk-ui {version}").as_bytes() => Ok(()),
        _ => Err(format!("AFK {version} no funciona en este equipo")),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::testing::Folder;
    use std::net::TcpListener;

    pub const NEW: &str = "999.0.0";

    fn package(files: &[(&str, &str, u32)]) -> Vec<u8> {
        let gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        let mut tar = tar::Builder::new(gzip);
        for (name, body, mode) in files {
            let mut header = tar::Header::new_gnu();
            header.set_size(body.len() as u64);
            header.set_mode(*mode);
            tar.append_data(&mut header, name, body.as_bytes()).unwrap();
        }
        tar.into_inner().unwrap().finish().unwrap()
    }

    /// A release whose program says it is `says`. With `spoil`, its package is
    /// not the one that was announced.
    pub fn publish(says: &str, spoil: bool) -> Source {
        let program = format!("#!/bin/sh\necho afk-ui {says}\n");
        let mut data = package(&[("afk/afk-ui", &program, 0o755), ("afk/afk", "new", 0o755), ("afk/LICENSE", "text", 0o644)]);
        let sum: String = digest(&SHA256, &data).as_ref().iter().map(|byte| format!("{byte:02x}")).collect();
        if spoil {
            data[20] ^= 1;
        }
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", server.local_addr().unwrap());
        let json = format!(
            r#"{{"tag_name": "v{NEW}", "assets": [{{"name": "afk.tar.gz", "size": {},
                "digest": "sha256:{sum}", "browser_download_url": "{address}/package"}}]}}"#,
            data.len()
        );
        std::thread::spawn(move || {
            for mut stream in server.incoming().flatten() {
                let mut request = [0; 2048];
                let read = stream.read(&mut request).unwrap_or(0);
                let body = if request[..read].starts_with(b"GET /package ") { &data } else { json.as_bytes() };
                let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = stream.write_all(body);
            }
        });
        Source::local(&format!("{address}/latest"))
    }

    /// An installed AFK.
    pub fn installed(folder: &Folder) -> Place {
        let data = folder.path().join("data");
        let programs = data.join("app");
        fs::create_dir_all(&programs).unwrap();
        fs::write(programs.join(MAIN), "old").unwrap();
        Place { home: folder.path().into(), data, programs }
    }

    fn text(path: PathBuf) -> String {
        fs::read_to_string(path).unwrap()
    }

    #[test]
    fn versions_are_compared_by_number() {
        assert!(is_newer("0.10.0", "0.9.9"));
        for old in ["0.9.9", "0.9.8", "1.0", "1.0.0-beta", ""] {
            assert!(!is_newer(old, "0.9.9"), "{old}");
        }
    }

    #[test]
    fn a_release_without_its_package_or_sum_is_refused() {
        for text in ["", "{}", r#"{"tag_name": "v2.0.0", "assets": []}"#, r#"{"tag_name": "v2.0.0", "assets": [{"name": "afk.tar.gz", "size": 1, "browser_download_url": "x", "digest": null}]}"#] {
            assert!(read(text).is_err(), "{text}");
        }
    }

    #[test]
    fn a_new_version_replaces_the_old_one_when_applied() {
        let folder = Folder::new();
        let place = installed(&folder);
        let source = publish(NEW, false);
        let release = source.newer().unwrap().unwrap();
        let mut seen = 0;
        source.fetch(&place, &release, &mut |done| seen = done).unwrap();
        assert_eq!(seen, release.size);
        assert_eq!(ready(&place).as_deref(), Some(NEW));
        assert_eq!(text(place.programs.join(MAIN)), "old");

        assert_eq!(apply(&place), Ok(true));
        runs(&place.programs.join(MAIN), NEW).unwrap();
        assert_eq!(text(place.programs.join("afk")), "new");
        assert!(!place.programs.join(MARK).exists() && !super::folder(&place).exists());
        assert_eq!(apply(&place), Ok(false));
    }

    #[test]
    fn an_update_cut_short_is_finished_later() {
        let folder = Folder::new();
        let place = installed(&folder);
        let source = publish(NEW, false);
        source.fetch(&place, &source.newer().unwrap().unwrap(), &mut |_| {}).unwrap();
        fs::rename(super::folder(&place).join("afk"), place.programs.join("afk")).unwrap();
        assert_eq!(apply(&place), Ok(true));
        runs(&place.programs.join(MAIN), NEW).unwrap();
    }

    #[test]
    fn a_version_that_is_damaged_or_does_not_work_is_not_kept() {
        for source in [publish(NEW, true), publish("0.0.1", false)] {
            let folder = Folder::new();
            let place = installed(&folder);
            let release = source.newer().unwrap().unwrap();
            assert!(source.fetch(&place, &release, &mut |_| {}).is_err());
            assert_eq!(ready(&place), None);
            assert_eq!(apply(&place), Ok(false));
            assert_eq!(text(place.programs.join(MAIN)), "old");
        }
    }

    #[test]
    fn a_package_cannot_write_outside_its_folder() {
        let folder = Folder::new();
        for name in ["afk/deep/file", "file"] {
            assert!(unpack(&package(&[(name, "x", 0o644)]), &folder.path().join("to")).is_err(), "{name}");
        }
    }

    #[test]
    fn only_an_installed_copy_replaces_itself() {
        let folder = Folder::new();
        let mut place = installed(&folder);
        assert!(supported(&place));
        place.programs = folder.path().into();
        assert!(!supported(&place));
    }
}
