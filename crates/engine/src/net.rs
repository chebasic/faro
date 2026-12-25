//! Downloads from Blizzard's public servers, always over HTTPS. What arrives
//! is checked against its key before anyone uses it.

use crate::key::Key;
use crate::text::{self, Row};
use crate::{Error, Outcome, Pause, blte, fail};
use std::io::Read;
use std::ops::Range;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{RecvTimeoutError, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// Blizzard's servers take up to a second or two to start each answer, and
/// the game is tens of thousands of requests: most connections are waiting.
const WORKERS: usize = 64;
const ATTEMPTS: u32 = 7;
/// No file is this large. More means something is wrong.
const LIMIT: u64 = 1 << 30;

/// What Blizzard serves now in a region.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub(crate) build: Key,
    pub(crate) servers: Key,
    pub(crate) keyring: Option<Key>,
    /// As published, for `.build.info`.
    pub(crate) hosts: String,
    pub(crate) urls: String,
    pub(crate) path: String,
}

/// Asks which release is current, and gives access to its files.
#[derive(Clone)]
pub struct Server {
    agent: ureq::Agent,
    /// Where versions are published, with `{region}` in it.
    versions: String,
    scheme: &'static str,
}

impl Default for Server {
    fn default() -> Self {
        Self::new("https://{region}.version.battle.net/v2/products", "https")
    }
}

impl Server {
    fn new(versions: &str, scheme: &'static str) -> Self {
        let agent = ureq::Agent::config_builder()
            .https_only(scheme == "https")
            .http_status_as_error(false)
            .max_redirects(0)
            .user_agent("afk")
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_recv_response(Some(Duration::from_secs(30)))
            // Long downloads are cut here, and go on with another request.
            .timeout_recv_body(Some(Duration::from_secs(60)))
            .max_idle_connections(WORKERS)
            .max_idle_connections_per_host(WORKERS)
            .build()
            .new_agent();
        Self { agent, versions: versions.into(), scheme }
    }

    #[cfg(any(test, feature = "testing"))]
    pub(crate) fn local(address: &str) -> Self {
        Self::new(&format!("http://{address}/{{region}}"), "http")
    }

    pub fn release(&self, product: &str, region: &str, pause: &Pause) -> Outcome<Release> {
        let current = self.table(product, "versions", "Region", region, pause)?;
        let servers = self.table(product, "cdns", "Name", region, pause)?;
        // Forever does not name a keyring. The game then uses the main one.
        let mut keyring = field(&current, "KeyRing").unwrap_or_default().to_owned();
        if keyring.is_empty() {
            let main = self.table("wow", "versions", "Region", region, pause)?;
            keyring = field(&main, "KeyRing").unwrap_or_default().to_owned();
        }
        Ok(Release {
            version: field(&current, "VersionsName")?.into(),
            build: Key::parse(field(&current, "BuildConfig")?)?,
            servers: Key::parse(field(&current, "CDNConfig")?)?,
            keyring: if keyring.is_empty() { None } else { Some(Key::parse(&keyring)?) },
            hosts: field(&servers, "Hosts")?.into(),
            urls: field(&servers, "Servers").unwrap_or_default().into(),
            path: field(&servers, "Path")?.into(),
        })
    }

    /// The newest launcher catalogue and where its files are.
    pub(crate) fn catalog(&self, region: &str, pause: &Pause) -> Outcome<(Key, Files)> {
        let root = self.versions.replace("{region}", region);
        let files = Files { server: self.clone(), roots: vec![root], pause: pause.clone(), received: Arc::default() };
        let versions = files.fetch("catalogs/versions", None, |data| text::table(&data))?;
        // `PUB-N` is the version of the catalogue's format, not a region.
        let published = versions
            .iter()
            .filter_map(|row| Some((row.get("Region")?.strip_prefix("PUB-")?.parse::<u32>().ok()?, row)))
            .max_by_key(|(number, _)| *number);
        let Some((_, published)) = published else {
            return fail("Blizzard no publica su catálogo");
        };
        let build = Key::parse(field(published, "BuildConfig")?)?;
        let servers = self.table("catalogs", "cdns", "Name", region, pause)?;
        let path = field(&servers, "Path")?;
        let roots = field(&servers, "Hosts")?.split_whitespace().map(|host| format!("{}://{host}/{path}", self.scheme));
        Ok((build, Files { server: self.clone(), roots: roots.collect(), pause: pause.clone(), received: Arc::default() }))
    }

    fn table(&self, product: &str, name: &str, column: &str, region: &str, pause: &Pause) -> Outcome<Row> {
        let root = self.versions.replace("{region}", region);
        let files = Files { server: self.clone(), roots: vec![root], pause: pause.clone(), received: Arc::default() };
        let rows = files.fetch(&format!("{product}/{name}"), None, |data| text::table(&data))?;
        match rows.into_iter().find(|row| row.get(column).is_some_and(|value| value == region)) {
            Some(row) => Ok(row),
            None => fail(format!("Blizzard no publica el juego en la región {region}")),
        }
    }

    pub(crate) fn files(&self, release: &Release, pause: &Pause) -> Files {
        let roots = release.hosts.split_whitespace().map(|host| format!("{}://{host}/{}", self.scheme, release.path));
        Files { server: self.clone(), roots: roots.collect(), pause: pause.clone(), received: Arc::default() }
    }
}

fn field<'a>(row: &'a Row, name: &str) -> Outcome<&'a str> {
    match row.get(name) {
        Some(value) => Ok(value),
        None => fail(format!("Blizzard no indica «{name}» en sus versiones")),
    }
}

#[derive(Clone)]
pub struct Files {
    server: Server,
    roots: Vec<String>,
    pause: Pause,
    /// Bytes that have arrived, for the speed.
    pub received: Arc<AtomicU64>,
}

impl Files {
    pub fn config(&self, key: Key) -> Outcome<Vec<u8>> {
        self.fetch(&format!("config/{}", key.path()), None, |data| {
            if Key::of(&data) == key { Ok(data) } else { fail(format!("Configuración {key} dañada")) }
        })
    }

    pub fn index(&self, key: Key) -> Outcome<Vec<u8>> {
        self.fetch(&format!("data/{}.index", key.path()), None, |data| crate::index::read(&data, key).map(|_| data))
    }

    pub fn file(&self, key: Key) -> Outcome<Vec<u8>> {
        self.fetch(&format!("data/{}", key.path()), None, |data| blte::verify(&data, key).map(|()| data))
    }

    /// A file stored as it is, named after its contents.
    pub fn plain(&self, key: Key) -> Outcome<Vec<u8>> {
        self.fetch(&format!("data/{}", key.path()), None, |data| {
            if Key::of(&data) == key { Ok(data) } else { fail(format!("Archivo {key} dañado")) }
        })
    }

    /// Several files of one archive in one request.
    pub fn slice(&self, archive: Key, span: Range<u64>, files: &[(Key, Range<u64>)]) -> Outcome<Vec<(Key, Vec<u8>)>> {
        self.fetch(&format!("data/{}", archive.path()), Some(span.clone()), |data| {
            files
                .iter()
                .map(|(key, place)| {
                    let file = &data[(place.start - span.start) as usize..(place.end - span.start) as usize];
                    blte::verify(file, *key).map(|()| (*key, file.to_vec()))
                })
                .collect()
        })
    }

    /// Tries every server several times, waiting longer after each round that
    /// brought nothing. A cut download goes on from where it was.
    fn fetch<T>(&self, path: &str, span: Option<Range<u64>>, read: impl Fn(Vec<u8>) -> Outcome<T>) -> Outcome<T> {
        static TURN: AtomicUsize = AtomicUsize::new(0);
        let turn = TURN.fetch_add(1, Ordering::Relaxed);
        let mut last = Error::Failed("Blizzard no indica ningún servidor".into());
        let mut data = Vec::new();
        let mut attempt = 0;
        while attempt < ATTEMPTS {
            let (before, mut absent) = (data.len(), 0);
            for server in 0..self.roots.len() {
                let url = format!("{}/{path}", self.roots[(turn + server) % self.roots.len()]);
                match self.get(&url, span.as_ref(), &mut data) {
                    Ok(true) => match read(std::mem::take(&mut data)) {
                        Ok(value) => return Ok(value),
                        Err(error) => last = error,
                    },
                    Ok(false) => absent += 1,
                    Err(Error::Paused) => return Err(Error::Paused),
                    Err(error) => last = error,
                }
            }
            if absent > 0 && absent == self.roots.len() {
                return fail("Blizzard ya no ofrece esta versión. Vuelve a intentarlo para usar la nueva");
            }
            if data.len() > before {
                attempt = 0;
                continue;
            }
            let until = Instant::now() + Duration::from_millis(250 << attempt);
            attempt += 1;
            while attempt < ATTEMPTS && Instant::now() < until {
                self.pause.check()?;
                thread::sleep(Duration::from_millis(50));
            }
        }
        Err(last)
    }

    /// Completes `data`, keeping what arrives even when it fails. `false` when
    /// the server does not have the file.
    fn get(&self, url: &str, span: Option<&Range<u64>>, data: &mut Vec<u8>) -> Outcome<bool> {
        self.pause.check()?;
        let offline = |error: &dyn std::fmt::Display| Error::Failed(format!("No hay conexión con Blizzard ({error})"));
        let start = span.map_or(0, |span| span.start) + data.len() as u64;
        let partial = span.is_some() || !data.is_empty();
        let mut request = self.server.agent.get(url);
        if partial {
            let end = span.map_or(String::new(), |span| (span.end - 1).to_string());
            request = request.header("Range", format!("bytes={start}-{end}"));
        }
        let response = request.call().map_err(|error| offline(&error))?;
        match (response.status().as_u16(), partial) {
            (200, false) | (206, true) => {}
            (404, _) => return Ok(false),
            (status, _) => {
                data.clear();
                return fail(format!("El servidor de Blizzard responde {status}"));
            }
        }
        if partial {
            let range = response.headers().get("content-range").and_then(|value| value.to_str().ok()).unwrap_or_default();
            if !range.starts_with(&format!("bytes {start}-")) {
                data.clear();
                return fail("El servidor de Blizzard envía otra parte del archivo");
            }
        }
        let length = span.map_or(LIMIT, |span| span.end - span.start);
        let mut body = response.into_body().into_reader().take(length + 1 - data.len() as u64);
        let mut block = vec![0; 64 << 10];
        loop {
            self.pause.check()?;
            match body.read(&mut block).map_err(|error| offline(&error))? {
                0 => break,
                count => {
                    data.extend_from_slice(&block[..count]);
                    self.received.fetch_add(count as u64, Ordering::Relaxed);
                }
            }
        }
        if span.is_some() && data.len() as u64 != length {
            if data.len() as u64 > length {
                data.clear();
            }
            return fail("La descarga ha llegado incompleta");
        }
        Ok(true)
    }
}

/// Runs `work` on every job in several threads. The caller's thread gets each
/// result in `each`, and a `tick` a few times per second to show progress.
pub fn parallel<J: Send + 'static, T: Send + 'static>(
    jobs: Vec<J>,
    work: impl Fn(J) -> Outcome<T> + Send + Sync + 'static,
    pause: &Pause,
    mut each: impl FnMut(T) -> Outcome,
    mut tick: impl FnMut(),
) -> Outcome {
    let mut left = jobs.len();
    let jobs = Arc::new(Mutex::new(jobs.into_iter()));
    let work = Arc::new(work);
    let (sender, results) = sync_channel(2);
    // The threads are not awaited: they end by themselves once nobody listens,
    // and a silent server must not hold up a pause.
    for _ in 0..WORKERS.min(left) {
        let (jobs, work, sender) = (jobs.clone(), work.clone(), sender.clone());
        thread::spawn(move || {
            loop {
                let Some(job) = jobs.lock().unwrap().next() else { break };
                if sender.send(work(job)).is_err() {
                    break;
                }
            }
        });
    }
    drop(sender);
    while left > 0 {
        pause.check()?;
        match results.recv_timeout(Duration::from_millis(200)) {
            Ok(result) => {
                each(result?)?;
                left -= 1;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return fail("La descarga se ha detenido por un error interno"),
        }
        tick();
    }
    Ok(())
}
