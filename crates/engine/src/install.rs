//! One folder with World of Warcraft: Forever in it. The same work installs,
//! updates and repairs: list what the current build needs, get what is
//! missing, and only then switch the game over to it.

use crate::casc::Store;
use crate::key::Key;
use crate::net::{Files, Release, Server, parallel};
use crate::text::Config;
use crate::{Outcome, Pause, blte, fail, index, manifest, sync_folder, write_file};
use afk_api::{Phase, Progress};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::ErrorKind;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

pub const PRODUCT: &str = "wowf";
/// From Blizzard's product configuration, like the game's folder.
pub const LANGUAGES: [&str; 10] =
    ["enUS", "deDE", "esES", "esMX", "frFR", "ruRU", "koKR", "ptBR", "zhTW", "zhCN"];
const FOLDER: &str = "_forever_";
/// AFK's own files, inside the installation.
const OWN: &str = ".faro";
/// Left free on the disk, for the indexes and for the game itself.
const MARGIN: u64 = 2 << 30;
/// Files of one archive this close are asked for together, up to `SLICE`.
/// What lies between them is thrown away, but costs less than another request.
const GAP: u64 = 128 << 10;
const SLICE: u64 = 4 << 20;

/// What the user picks when installing. Updates keep it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    /// `eu`, `us` or `kr`.
    pub region: String,
    pub language: String,
    pub high_res: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    pub choice: Choice,
    pub version: String,
    build: Key,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    NotInstalled,
    /// Some work stopped before its end. The game must not be opened.
    Unfinished(Choice),
    Installed(Installed),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Work {
    Install(Choice),
    Update,
    /// Reads every file again and replaces the damaged ones.
    Verify,
    /// Goes on with whatever was unfinished.
    Resume,
}

pub struct Installation {
    root: PathBuf,
}

struct Plan {
    /// Files for the storage, with their encoded size.
    stored: Vec<(Key, u64)>,
    loose: Vec<Loose>,
}

struct Loose {
    path: PathBuf,
    content: Key,
    encoded: Key,
    size: u64,
}

impl Installation {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn status(&self) -> Outcome<Status> {
        if let Some(text) = read(&self.own("pending"))? {
            return Ok(Status::Unfinished(choice(&text)?));
        }
        let Some(text) = read(&self.own("installed"))? else { return Ok(Status::NotInstalled) };
        let config = Config::parse(text.as_bytes())?;
        Ok(Status::Installed(Installed {
            choice: choice(&text)?,
            version: config.list("version").join(" "),
            build: config.key("build", 0)?,
        }))
    }

    /// The release to update to, if there is one.
    pub fn update(&self, server: &Server) -> Outcome<Option<Release>> {
        let Status::Installed(installed) = self.status()? else { return Ok(None) };
        let release = server.release(PRODUCT, &installed.choice.region, &Pause::default())?;
        Ok((release.build != installed.build).then_some(release))
    }

    /// Keeps everyone else out: hold it while the game is open, too.
    pub fn lock(&self) -> Outcome<File> {
        fs::create_dir_all(self.root.join(OWN))?;
        let file = OpenOptions::new().create(true).append(true).open(self.own("lock"))?;
        match file.try_lock() {
            Ok(()) => Ok(file),
            Err(TryLockError::WouldBlock) => fail("El juego está abierto o AFK ya trabaja en él"),
            Err(TryLockError::Error(error)) => Err(error.into()),
        }
    }

    /// Does the work, or as much as `pause` allows. It can always be resumed.
    pub fn run(&self, work: Work, server: &Server, pause: &Pause, report: &mut dyn FnMut(Progress)) -> Outcome<Installed> {
        let status = self.status()?;
        let choice = match (&work, &status) {
            (Work::Install(choice), Status::NotInstalled) => {
                self.check_empty()?;
                choice.clone()
            }
            (Work::Install(choice), Status::Unfinished(old)) if choice == old => choice.clone(),
            (Work::Install(_), _) => return fail("Ya hay una instalación en esa carpeta"),
            (_, Status::NotInstalled) => return fail("El juego no está instalado en esa carpeta"),
            (_, Status::Unfinished(choice)) => choice.clone(),
            (_, Status::Installed(installed)) => installed.choice.clone(),
        };
        if !LANGUAGES.contains(&choice.language.as_str()) || !["eu", "us", "kr"].contains(&choice.region.as_str()) {
            return fail("Idioma o región no disponibles");
        }
        let _lock = self.lock()?;
        // A repair that stopped goes on as one: it may not have read it all.
        let verify = work == Work::Verify || read(&self.own("pending"))?.is_some_and(|text| text.contains("verify = 1"));
        let mut note = describe(&choice);
        if verify {
            note.push_str("verify = 1\n");
        }
        write_file(&self.own("pending"), note.as_bytes())?;
        let mut meter = Meter { report, started: Instant::now(), window: (Instant::now(), 0), speed: 0 };
        Job { place: self, choice, verify, server, pause }.run(&mut meter)
    }

    /// Gives up unfinished work. What was downloaded stays, and serves for the
    /// next installation or update.
    pub fn cancel(&self) -> Outcome {
        if !matches!(self.status()?, Status::Unfinished(_)) {
            return Ok(());
        }
        let _lock = self.lock()?;
        if self.own("switching").exists() {
            return fail("Ya solo falta terminar y el juego está a medio cambiar. Reanúdalo");
        }
        if self.own("installed").exists() {
            // The game goes on writing where its indexes say that data ends, so
            // they must count what has arrived since.
            let folder = self.root.join("Data/data");
            Store::open(folder, self.own("journal"), false)?.publish()?;
        } else {
            write_file(&self.own("cancelled"), b"")?;
        }
        fs::remove_file(self.own("pending"))?;
        sync_folder(&self.root.join(OWN))
    }

    fn own(&self, name: &str) -> PathBuf {
        self.root.join(OWN).join(name)
    }

    /// Nothing of the user's gets mixed with the game.
    fn check_empty(&self) -> Outcome {
        if self.own("cancelled").exists() {
            return Ok(());
        }
        let entries = match fs::read_dir(&self.root) {
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
            other => other?,
        };
        for entry in entries {
            if entry?.file_name() != OWN {
                return fail("La carpeta de instalación debe estar vacía");
            }
        }
        Ok(())
    }
}

struct Job<'a> {
    place: &'a Installation,
    choice: Choice,
    verify: bool,
    server: &'a Server,
    pause: &'a Pause,
}

impl Job<'_> {
    fn run(&self, meter: &mut Meter) -> Outcome<Installed> {
        meter.show(Phase::Preparing, 0, 0, 0);
        let data = self.place.root.join("Data");
        let mut store = Store::open(data.join("data"), self.place.own("journal"), self.verify)?;
        let release = self.server.release(PRODUCT, &self.choice.region, self.pause)?;
        let files = self.server.files(&release, self.pause);
        let config = |key: Key| -> Outcome<Config> {
            let path = data.join("config").join(key.path());
            let text = match fs::read(&path) {
                Ok(text) if Key::of(&text) == key => text,
                _ => {
                    let text = files.config(key)?;
                    write_file(&path, &text)?;
                    text
                }
            };
            Config::parse(&text)
        };
        let (build, servers) = (config(release.build)?, config(release.servers)?);
        if let Some(keyring) = release.keyring {
            config(keyring)?;
        }

        let plan = self.plan(&build, &mut store, &files, meter)?;
        if self.verify {
            self.check_stored(&plan, &mut store, meter)?;
        }
        let missing: Vec<_> = plan.stored.iter().copied().filter(|(key, _)| !store.has(*key)).collect();
        let staging = self.place.own("staging");
        let game = self.place.root.join(FOLDER);
        let mut changed = Vec::new();
        for file in &plan.loose {
            self.pause.check()?;
            let sound = |folder: &Path| fs::read(folder.join(&file.path)).is_ok_and(|data| Key::of(&data) == file.content);
            if sound(&game) {
                // Left by an update to a build that is no longer current.
                let _ = fs::remove_file(staging.join(&file.path));
            } else if !sound(&staging) {
                changed.push(file);
            }
        }
        let bytes = missing.iter().map(|file| file.1).sum::<u64>() + changed.iter().map(|file| file.size).sum::<u64>();
        let free = free_space(&self.place.root)?;
        if free < bytes + MARGIN {
            return fail(format!(
                "Falta espacio: hacen falta {:.1} GB y quedan {:.1} GB",
                (bytes + MARGIN) as f64 / 1e9,
                free as f64 / 1e9
            ));
        }

        let result = self.download(&plan, missing, changed, &servers, &files, &mut store, meter);
        // Whatever stopped it, what has arrived stays.
        store.save()?;
        result?;
        self.finish(&release, &plan, store, meter)
    }

    /// Reads the build's lists, which the game needs in its storage as well.
    fn plan(&self, build: &Config, store: &mut Store, files: &Files, meter: &mut Meter) -> Outcome<Plan> {
        let own: Vec<_> = build.files().filter(|(name, ..)| *name != "size").map(|(_, key, size)| (key, size)).collect();
        let lists = ["install", "download", "encoding"].map(|name| build.key(name, 1));
        let [install, download, encoding] = lists;
        let (install, download, encoding) = (install?, download?, encoding?);

        // A damaged list would leave nothing to repair with.
        for key in [install, download, encoding] {
            if store.has(key) && store.read(key).is_err() {
                store.forget(key)?;
            }
        }
        let mut wanted: Vec<_> = own.iter().copied().filter(|(key, _)| !store.has(*key)).collect();
        wanted.sort();
        wanted.dedup();
        let total = wanted.iter().map(|file| file.1).sum();
        let source = files.clone();
        let received = files.received.load(Ordering::Relaxed);
        let mut show = || {
            let done = files.received.load(Ordering::Relaxed) - received;
            meter.show(Phase::Preparing, done, total, done);
        };
        let get = move |(key, _): (Key, u64)| source.file(key).map(|data| (key, data));
        parallel(wanted, get, self.pause, |(key, data)| store.add(key, &data), &mut show)?;
        store.save()?;

        let region = self.choice.region.to_uppercase();
        let mut tags = vec!["Windows", "x86_64", &region, &self.choice.language, "speech", "text"];
        if self.choice.high_res {
            tags.push("HighRes");
        }
        let list = |key: Key| blte::decode(&store.read(key)?, key);
        let encoding = list(encoding)?;
        let encoding = manifest::Encoding::parse(&encoding)?;
        let mut names = Names::default();
        let mut loose = Vec::new();
        for file in manifest::install(&list(install)?, &tags)? {
            let encoded = encoding.find(file.content)?;
            loose.push(Loose { path: names.path(&file.path)?, content: file.content, encoded, size: file.size });
        }
        if !loose.iter().any(|file| file.path == Path::new("Wow.exe")) {
            return fail("Blizzard no ofrece el juego con esas opciones");
        }
        let outside: HashSet<Key> = loose.iter().map(|file| file.encoded).collect();
        let mut stored = manifest::download(&list(download)?, &tags)?;
        stored.retain(|(key, _)| !outside.contains(key));
        let root = encoding.find(build.key("root", 0)?)?;
        if !stored.iter().any(|file| file.0 == root) {
            stored.push((root, 0));
        }
        stored.extend(own);
        stored.sort();
        stored.dedup_by_key(|file| file.0);
        Ok(Plan { stored, loose })
    }

    fn check_stored(&self, plan: &Plan, store: &mut Store, meter: &mut Meter) -> Outcome {
        let sizes: HashMap<Key, u64> = plan.stored.iter().copied().filter(|(key, _)| store.has(*key)).collect();
        let total = sizes.values().sum();
        let mut keys: Vec<Key> = sizes.keys().copied().collect();
        store.sort_by_place(&mut keys);
        let mut done = 0;
        for key in keys {
            self.pause.check()?;
            if store.read(key).is_err() {
                store.forget(key)?;
            }
            done += sizes[&key];
            meter.show(Phase::Verifying, done, total, done);
        }
        store.save()
    }

    #[allow(clippy::too_many_arguments)]
    fn download(
        &self,
        plan: &Plan,
        missing: Vec<(Key, u64)>,
        changed: Vec<&Loose>,
        servers: &Config,
        files: &Files,
        store: &mut Store,
        meter: &mut Meter,
    ) -> Outcome {
        if missing.is_empty() && changed.is_empty() {
            return Ok(());
        }
        let absent: u64 = missing.iter().map(|file| file.1).sum();
        // The same content can go to several places.
        let mut loose: HashMap<Key, Vec<&Loose>> = HashMap::new();
        changed.into_iter().for_each(|file| loose.entry(file.encoded).or_default().push(file));
        let extra: u64 = loose.values().map(|files| files[0].size).sum();
        let total = plan.stored.iter().map(|file| file.1).sum::<u64>() + extra;
        let mut wanted: HashMap<Key, u64> = missing.into_iter().collect();
        wanted.extend(loose.iter().map(|(key, file)| (*key, file[0].size)));

        let (jobs, start) = (self.locate(&wanted, servers, files, meter)?, total - absent - extra);
        let source = files.clone();
        let work = move |job: Slice| match job.archive {
            Some(archive) => source.slice(archive, job.span, &job.files),
            None => job.files.iter().map(|(key, _)| source.file(*key).map(|data| (*key, data))).collect(),
        };
        let done = std::cell::Cell::new(start);
        let staging = self.place.own("staging");
        let each = |arrived: Vec<(Key, Vec<u8>)>| {
            for (key, data) in arrived {
                match loose.get(&key) {
                    Some(files) => {
                        let content = blte::decode(&data, key)?;
                        for file in files {
                            if Key::of(&content) != file.content {
                                return fail(format!("{} ha llegado dañado", file.path.display()));
                            }
                            write_file(&staging.join(&file.path), &content)?;
                        }
                    }
                    None => store.add(key, &data)?,
                }
                done.set(done.get() + wanted[&key]);
            }
            Ok(())
        };
        parallel(jobs, work, self.pause, each, || {
            meter.show(Phase::Downloading, done.get(), total, files.received.load(Ordering::Relaxed));
        })
    }

    /// Finds the wanted files in Blizzard's archives, and groups neighbours.
    fn locate(&self, wanted: &HashMap<Key, u64>, servers: &Config, files: &Files, meter: &mut Meter) -> Outcome<Vec<Slice>> {
        let archives: Vec<Key> = servers.list("archives").iter().map(|key| Key::parse(key)).collect::<Outcome<_>>()?;
        // The game reads these indexes from here as well.
        let folder = self.place.root.join("Data/indices");
        fs::create_dir_all(&folder)?;
        let source = files.clone();
        let size = |position| servers.number("archives-index-size", position).unwrap_or(0);
        let total = (0..archives.len()).map(size).sum();
        let sizes: HashMap<Key, u64> = archives.iter().enumerate().map(|(i, key)| (*key, size(i))).collect();
        let get = move |archive: Key| {
            let path = folder.join(format!("{archive}.index"));
            if let Ok(entries) = fs::read(&path).map_err(Into::into).and_then(|data| index::read(&data, archive)) {
                return Ok((archive, entries));
            }
            let data = source.index(archive)?;
            write_file(&path, &data)?;
            Ok((archive, index::read(&data, archive)?))
        };
        let mut places: HashMap<Key, (Key, Range<u64>)> = HashMap::new();
        let read = std::cell::Cell::new(0);
        let each = |(archive, entries): (Key, Vec<index::Entry>)| {
            read.set(read.get() + sizes[&archive]);
            for entry in entries {
                if wanted.contains_key(&entry.key) {
                    places.insert(entry.key, (archive, entry.offset..entry.offset + entry.size));
                }
            }
            Ok(())
        };
        parallel(archives, get, self.pause, each, || {
            meter.show(Phase::Preparing, read.get(), total, files.received.load(Ordering::Relaxed));
        })?;

        let alone = wanted.keys().filter(|key| !places.contains_key(key));
        let mut jobs: Vec<_> = alone.map(|key| Slice { archive: None, span: 0..0, files: vec![(*key, 0..0)] }).collect();
        let mut places: Vec<_> = places.into_iter().map(|(key, (archive, place))| (archive, place.start, place.end, key)).collect();
        places.sort();
        for (archive, start, end, key) in places {
            match jobs.last_mut() {
                Some(job)
                    if job.archive == Some(archive) && start <= job.span.end + GAP && end - job.span.start <= SLICE =>
                {
                    job.span.end = end.max(job.span.end);
                    job.files.push((key, start..end));
                }
                _ => jobs.push(Slice { archive: Some(archive), span: start..end, files: vec![(key, start..end)] }),
            }
        }
        Ok(jobs)
    }

    /// Switches the game over. Every step can be repeated after a power cut.
    fn finish(&self, release: &Release, plan: &Plan, mut store: Store, meter: &mut Meter) -> Outcome<Installed> {
        self.pause.check()?;
        meter.show(Phase::Finishing, 0, 0, 0);
        store.publish()?;
        // From here on, the game is neither the old one nor the new one.
        write_file(&self.place.own("switching"), b"")?;
        let (game, staging) = (self.place.root.join(FOLDER), self.place.own("staging"));
        for file in &plan.loose {
            let (from, to) = (staging.join(&file.path), game.join(&file.path));
            if from.exists() {
                fs::create_dir_all(to.parent().unwrap())?;
                fs::rename(&from, &to)?;
                sync_folder(to.parent().unwrap())?;
            } else if !to.exists() {
                return fail(format!("Falta {}", file.path.display()));
            }
        }
        write_file(&game.join(".flavor.info"), format!("Product Flavor!STRING:0\n{PRODUCT}\n").as_bytes())?;
        let (region, language) = (self.choice.region.to_uppercase(), &self.choice.language);
        let settings = game.join("WTF/Config.wtf");
        if !settings.exists() {
            let text = format!("SET portal \"{region}\"\nSET textLocale \"{language}\"\nSET audioLocale \"{language}\"\n");
            write_file(&settings, text.as_bytes())?;
        }
        write_file(&self.place.root.join(".build.info"), self.build_info(release).as_bytes())?;
        let text = format!("{}version = {}\nbuild = {}\n", describe(&self.choice), release.version, release.build);
        write_file(&self.place.own("installed"), text.as_bytes())?;
        fs::remove_file(self.place.own("switching"))?;
        fs::remove_file(self.place.own("pending"))?;
        sync_folder(&self.place.root.join(OWN))?;
        let _ = fs::remove_dir_all(staging);
        Ok(Installed { choice: self.choice.clone(), version: release.version.clone(), build: release.build })
    }

    /// The table that tells the game which build it is.
    fn build_info(&self, release: &Release) -> String {
        let high_res = if self.choice.high_res { " HighRes?" } else { "" };
        let tags = ["speech", "text"].map(|kind| {
            format!("Windows x86_64 {}? {} {kind}?{high_res}", self.choice.region.to_uppercase(), self.choice.language)
        });
        let columns = [
            ("Branch!STRING:0", self.choice.region.clone()),
            ("Active!DEC:1", "1".into()),
            ("Build Key!HEX:16", release.build.to_string()),
            ("CDN Key!HEX:16", release.servers.to_string()),
            ("Install Key!HEX:16", String::new()),
            ("IM Size!DEC:4", String::new()),
            ("CDN Path!STRING:0", release.path.clone()),
            ("CDN Hosts!STRING:0", release.hosts.clone()),
            ("CDN Servers!STRING:0", release.urls.clone()),
            ("Tags!STRING:0", tags.join(":")),
            ("Armadillo!STRING:0", String::new()),
            ("Last Activated!STRING:0", String::new()),
            ("Version!STRING:0", release.version.clone()),
            ("KeyRing!HEX:16", release.keyring.map_or(String::new(), |key| key.to_string())),
            ("Product!STRING:0", PRODUCT.into()),
        ];
        let (names, values): (Vec<_>, Vec<_>) = columns.into_iter().unzip();
        format!("{}\n{}\n", names.join("|"), values.join("|"))
    }
}

/// One request: some files of an archive, or one file on its own.
struct Slice {
    archive: Option<Key>,
    span: Range<u64>,
    files: Vec<(Key, Range<u64>)>,
}

/// Blizzard's paths as folders on a disk that tells `Utils` from `UTILS`.
#[derive(Default)]
struct Names(HashMap<String, String>);

impl Names {
    fn path(&mut self, name: &str) -> Outcome<PathBuf> {
        let mut path = PathBuf::new();
        let mut parts = name.split(['\\', '/']).peekable();
        while let Some(part) = parts.next() {
            if ["", ".", ".."].contains(&part) || part.contains(|c: char| c == ':' || c.is_control()) {
                return fail(format!("Blizzard indica un archivo con un nombre no válido: {name:?}"));
            }
            if parts.peek().is_none() {
                path.push(part);
            } else {
                // The first spelling of a folder wins.
                let key = path.join(part).to_string_lossy().to_lowercase();
                path.push(self.0.entry(key).or_insert_with(|| part.into()));
            }
        }
        Ok(path)
    }
}

/// Between reports. None in tests, which pause on one and may download
/// everything sooner than that.
const QUIET: Duration = Duration::from_millis(if cfg!(test) { 0 } else { 100 });

struct Meter<'a> {
    report: &'a mut dyn FnMut(Progress),
    started: Instant,
    /// When the speed was last measured, and the bytes until then.
    window: (Instant, u64),
    speed: u64,
}

impl Meter<'_> {
    fn show(&mut self, phase: Phase, done: u64, total: u64, moved: u64) {
        let time = self.window.0.elapsed();
        if moved < self.window.1 {
            (self.window, self.speed) = ((Instant::now(), moved), 0);
        } else if time >= Duration::from_secs(1) {
            let now = ((moved - self.window.1) as f64 / time.as_secs_f64()) as u64;
            self.speed = if self.speed == 0 { now } else { (self.speed * 3 + now) / 4 };
            self.window = (Instant::now(), moved);
        }
        // Checking small files would otherwise report thousands of times.
        if done < total && self.started.elapsed() < QUIET {
            return;
        }
        self.started = Instant::now();
        (self.report)(Progress { phase, done: done.min(total), total, bytes_per_second: self.speed });
    }
}

/// What this user can still write on the disk that holds a folder.
pub fn free_space(folder: &Path) -> Outcome<u64> {
    let disk = rustix::fs::statvfs(folder).map_err(std::io::Error::from)?;
    Ok(disk.f_bavail * disk.f_frsize)
}

fn read(path: &Path) -> Outcome<Option<String>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn describe(choice: &Choice) -> String {
    let Choice { region, language, high_res } = choice;
    format!("region = {region}\nlanguage = {language}\nhigh_res = {}\n", *high_res as u8)
}

fn choice(text: &str) -> Outcome<Choice> {
    let config = Config::parse(text.as_bytes())?;
    match (config.list("region"), config.list("language")) {
        ([region], [language]) => Ok(Choice {
            region: region.clone(),
            language: language.clone(),
            high_res: config.number("high_res", 0) == Some(1),
        }),
        _ => fail("Los datos de AFK sobre la instalación están dañados"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Error;
    use crate::testing::{Folder, Site};

    fn choice() -> Choice {
        Choice { region: "eu".into(), language: "esES".into(), high_res: false }
    }

    fn run(place: &Installation, work: Work, site: &Site) -> Outcome<Installed> {
        place.run(work, &site.server(), &Pause::default(), &mut |_| {})
    }

    /// Every file of the site that this choice needs is there and sound.
    fn complete(folder: &Folder, site: &Site) -> bool {
        let store = Store::open(folder.path().join("Data/data"), folder.path().join("unused"), false).unwrap();
        site.stored().iter().all(|(key, data)| store.read(*key).is_ok_and(|found| found == *data))
    }

    #[test]
    fn installs_updates_and_repairs() {
        let (folder, site) = (Folder::new(), Site::new());
        site.publish("1.0", 300);
        let place = Installation::new(folder.path());
        assert_eq!(place.status().unwrap(), Status::NotInstalled);
        let mut phases = Vec::new();
        let installed = place
            .run(Work::Install(choice()), &site.server(), &Pause::default(), &mut |progress| {
                assert!(progress.done <= progress.total);
                phases.push(progress.phase);
            })
            .unwrap();
        assert_eq!((installed.version.as_str(), &installed.choice), ("1.0", &choice()));
        assert!(phases.contains(&Phase::Downloading) && phases.last() == Some(&Phase::Finishing));
        assert!(complete(&folder, &site));
        let game = folder.path().join("_forever_");
        assert_eq!(fs::read(game.join("Wow.exe")).unwrap(), b"game 1.0");
        // Folders have one spelling only, and equal files are all there.
        assert_eq!(fs::read(game.join("Utils/a.dll")).unwrap(), fs::read(game.join("Utils/b.dll")).unwrap());
        assert!(!game.join("game.app").exists());
        let info = fs::read_to_string(folder.path().join(".build.info")).unwrap();
        assert!(info.ends_with("|wowf\n") && info.contains("|1.0|"), "{info}");

        assert_eq!(place.update(&site.server()).unwrap(), None);
        fs::write(game.join("WTF/Config.wtf"), "mine").unwrap();
        site.publish("1.1", 340);
        assert_eq!(place.update(&site.server()).unwrap().unwrap().version, "1.1");
        let before = site.sent();
        assert_eq!(run(&place, Work::Update, &site).unwrap().version, "1.1");
        assert!(site.sent() - before < 200_000, "downloads only what is new");
        assert!(complete(&folder, &site));
        assert_eq!(fs::read(game.join("Wow.exe")).unwrap(), b"game 1.1");
        assert_eq!(fs::read(game.join("WTF/Config.wtf")).unwrap(), b"mine");

        // Damage in the storage, the indexes and the game's folder.
        let segment = folder.path().join("Data/data/data.000");
        let mut bytes = fs::read(&segment).unwrap();
        let middle = bytes.len() / 2;
        bytes[middle..middle + 5000].fill(0xee);
        fs::write(&segment, bytes).unwrap();
        fs::remove_file(folder.path().join("Data/data/0500000002.idx")).unwrap();
        fs::write(game.join("Wow.exe"), "virus").unwrap();
        run(&place, Work::Verify, &site).unwrap();
        assert!(complete(&folder, &site));
        assert_eq!(fs::read(game.join("Wow.exe")).unwrap(), b"game 1.1");
    }

    #[test]
    fn resumes_after_pauses_and_cut_connections() {
        let (folder, site) = (Folder::new(), Site::new());
        site.publish("1.0", 3000);
        site.cut_connections();
        let place = Installation::new(folder.path());
        let mut work = Work::Install(choice());
        let mut pauses = 0;
        loop {
            let pause = Pause::default();
            let mut first = None;
            let result = place.run(work, &site.server(), &pause, &mut |progress| {
                if progress.phase == Phase::Downloading && progress.done > *first.get_or_insert(progress.done) {
                    pause.stop();
                }
            });
            work = Work::Resume;
            match result {
                Err(Error::Paused) => pauses += 1,
                other => break assert_eq!(other.unwrap().version, "1.0"),
            }
            assert_eq!(place.status().unwrap(), Status::Unfinished(choice()));
        }
        assert!(pauses > 0);
        assert!(complete(&folder, &site));
        assert!(matches!(place.status().unwrap(), Status::Installed(_)));
    }

    /// Stops the work once some of the download has arrived.
    fn stop_halfway(place: &Installation, work: Work, site: &Site) {
        let pause = Pause::default();
        let mut first = None;
        let result = place.run(work, &site.server(), &pause, &mut |progress| {
            if progress.phase == Phase::Downloading && progress.done > *first.get_or_insert(progress.done) {
                pause.stop();
            }
        });
        assert_eq!(result, Err(Error::Paused));
    }

    #[test]
    fn a_cancelled_installation_can_start_again() {
        let (folder, site) = (Folder::new(), Site::new());
        site.publish("1.0", 3000);
        let place = Installation::new(folder.path());
        stop_halfway(&place, Work::Install(choice()), &site);
        place.cancel().unwrap();
        assert_eq!(place.status().unwrap(), Status::NotInstalled);
        assert!(!folder.path().join("_forever_").exists());
        run(&place, Work::Install(choice()), &site).unwrap();
        assert!(complete(&folder, &site));
    }

    #[test]
    fn a_cancelled_update_leaves_the_old_game_whole() {
        let (folder, site) = (Folder::new(), Site::new());
        site.publish("1.0", 300);
        let place = Installation::new(folder.path());
        let old = run(&place, Work::Install(choice()), &site).unwrap();
        let files = site.stored();
        site.publish("1.1", 3000);
        stop_halfway(&place, Work::Update, &site);
        place.cancel().unwrap();
        assert_eq!(place.status().unwrap(), Status::Installed(old));
        assert_eq!(fs::read(folder.path().join("_forever_/Wow.exe")).unwrap(), b"game 1.0");
        // As the game sees it: from the indexes, without AFK's journal.
        let store = Store::open(folder.path().join("Data/data"), folder.path().join("unused"), false).unwrap();
        assert!(files.iter().all(|(key, data)| store.read(*key).is_ok_and(|found| found == *data)));
        assert_eq!(run(&place, Work::Update, &site).unwrap().version, "1.1");
        assert!(complete(&folder, &site));

        // Halfway through the change there is no way back.
        fs::write(place.own("pending"), describe(&choice())).unwrap();
        fs::write(place.own("switching"), "").unwrap();
        assert!(place.cancel().is_err());
        run(&place, Work::Resume, &site).unwrap();
        assert!(!place.own("switching").exists());
    }

    #[test]
    fn refuses_what_it_should_not_touch() {
        let (folder, site) = (Folder::new(), Site::new());
        site.publish("1.0", 10);
        let place = Installation::new(folder.path());
        assert!(run(&place, Work::Verify, &site).is_err());
        fs::write(folder.path().join("photo.jpg"), "mine").unwrap();
        assert!(run(&place, Work::Install(choice()), &site).is_err());
        assert!(!folder.path().join(OWN).exists());
        fs::remove_file(folder.path().join("photo.jpg")).unwrap();
        let lock = place.lock().unwrap();
        assert!(run(&place, Work::Install(choice()), &site).is_err());
        drop(lock);
        run(&place, Work::Install(choice()), &site).unwrap();
    }

    #[test]
    fn paths_stay_inside_the_game() {
        let mut names = Names::default();
        for bad in ["..\\x", "a\\..\\..\\x", "/etc/x", "C:\\x", "a\\\\b", ""] {
            assert!(names.path(bad).is_err(), "{bad}");
        }
        assert_eq!(names.path("Utils\\Deep\\a").unwrap(), Path::new("Utils/Deep/a"));
        assert_eq!(names.path("UTILS\\DEEP\\B").unwrap(), Path::new("Utils/Deep/B"));
    }

    /// Against Blizzard's own servers, with an installation cut short in the
    /// folder `AFK_LIVE`: finishes it with only what has arrived so far.
    #[test]
    #[ignore = "uses the network and a partial installation"]
    fn finishes_a_part_of_the_real_game() {
        let place = Installation::new(std::env::var("AFK_LIVE").unwrap());
        let Status::Unfinished(choice) = place.status().unwrap() else { panic!("nothing to finish") };
        let (server, pause) = (Server::default(), Pause::default());
        let mut store = Store::open(place.root.join("Data/data"), place.own("journal"), false).unwrap();
        let release = server.release(PRODUCT, &choice.region, &pause).unwrap();
        let files = server.files(&release, &pause);
        let config = |key: Key| Config::parse(&files.config(key).unwrap()).unwrap();
        let (build, servers) = (config(release.build), config(release.servers));
        let mut ignore = |_| {};
        let mut meter = Meter { report: &mut ignore, started: Instant::now(), window: (Instant::now(), 0), speed: 0 };
        let job = Job { place: &place, choice, verify: false, server: &server, pause: &pause };
        let mut plan = job.plan(&build, &mut store, &files, &mut meter).unwrap();

        // Every file of the whole game can be found, with the promised size.
        let mut wanted: HashMap<Key, u64> = plan.stored.iter().copied().collect();
        wanted.extend(plan.loose.iter().map(|file| (file.encoded, 0)));
        let slices = job.locate(&wanted, &servers, &files, &mut meter).unwrap();
        let alone: Vec<Key> = slices.iter().filter(|job| job.archive.is_none()).map(|job| job.files[0].0).collect();
        let grouped = slices.iter().filter(|job| job.archive.is_some());
        for (key, span) in grouped.flat_map(|job| &job.files) {
            assert!([0, span.end - span.start].contains(&wanted[key]), "{key}");
        }
        println!("{} files, {} requests, {} outside archives", wanted.len(), slices.len(), alone.len());
        for key in alone.iter().filter(|key| wanted[key] < 1 << 20).take(20) {
            files.file(*key).unwrap();
        }

        plan.stored.retain(|(key, _)| store.has(*key));
        let loose = plan.loose.iter().collect();
        job.download(&plan, Vec::new(), loose, &servers, &files, &mut store, &mut meter).unwrap();
        println!("{}", job.finish(&release, &plan, store, &mut meter).unwrap().version);
        let store = Store::open(place.root.join("Data/data"), place.own("journal"), false).unwrap();
        assert!(plan.stored.iter().all(|(key, _)| store.read(*key).is_ok()));
        println!("{} files in the storage", plan.stored.len());
    }
}
