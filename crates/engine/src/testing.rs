//! Temporary folders and a stand-in for Blizzard's servers.
#![allow(clippy::new_without_default)]

use crate::blte::tests::pack;
use crate::key::Key;
use crate::net::Server;
use crate::{index, manifest};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

pub struct Folder(PathBuf);

impl Folder {
    pub fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!("afk-test-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        let path = std::env::temp_dir().join(name);
        fs::create_dir(&path).unwrap();
        Self(path.canonicalize().unwrap())
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}


/// A stand-in for Blizzard's servers with a small made-up game.
pub struct Site {
    address: String,
    shared: Arc<Shared>,
}

#[derive(Default)]
struct Shared {
    files: Mutex<HashMap<String, Vec<u8>>>,
    stored: Mutex<Vec<(Key, Vec<u8>)>>,
    /// Paths already asked for, when first answers are to be cut in half.
    cut: Mutex<Option<HashSet<String>>>,
    sent: AtomicUsize,
    held: AtomicBool,
}

impl Site {
    pub fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let shared: Arc<Shared> = Arc::default();
        let server = shared.clone();
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let server = server.clone();
                thread::spawn(move || server.answer(stream));
            }
        });
        Self { address, shared }
    }

    pub fn server(&self) -> Server {
        Server::local(&self.address)
    }

    pub fn stored(&self) -> Vec<(Key, Vec<u8>)> {
        self.shared.stored.lock().unwrap().clone()
    }

    pub fn sent(&self) -> usize {
        self.shared.sent.load(Ordering::Relaxed)
    }

    pub fn cut_connections(&self) {
        *self.shared.cut.lock().unwrap() = Some(HashSet::new());
    }

    /// While held, requests for part of a file get no answer, so a download
    /// cannot end before its test is done with it.
    pub fn hold(&self, held: bool) {
        self.shared.held.store(held, Ordering::Relaxed);
    }

    fn put(&self, path: String, data: Vec<u8>) {
        self.shared.files.lock().unwrap().insert(path, data);
    }

    fn put_file(&self, kind: &str, data: Vec<u8>) -> Key {
        let key = Key::of(&data);
        self.put(format!("/tpr/{kind}/{}", key.path()), data);
        key
    }

    /// Replaces the current release with one of `count` stored files.
    pub fn publish(&self, version: &str, count: u32) {
        let content = |i: u32| format!("file {i} ").repeat(60 + i as usize % 50).into_bytes();
        let mut stored = Vec::new();
        let mut encoding = Vec::new();
        let (mut archives, mut sizes) = (String::new(), String::new());
        let numbers: Vec<u32> = (0..count).collect();
        for numbers in numbers.chunks(100) {
            let (mut archive, mut rows) = (Vec::new(), Vec::new());
            for &i in numbers {
                let (key, data) = pack(&[b"", &content(i)]);
                // The odd file is left on its own, outside the archive.
                if i % 40 == 7 {
                    self.put(format!("/tpr/data/{}", key.path()), data.clone());
                } else {
                    rows.push((key, data.len() as u32, archive.len() as u32));
                    archive.extend(&data);
                }
                encoding.push((Key::of(&content(i)), key));
                stored.push((key, data));
            }
            let (name, index) = index::tests::build(&rows);
            archives.push_str(&format!(" {name}"));
            sizes.push_str(&format!(" {}", index.len()));
            self.put(format!("/tpr/data/{}", name.path()), archive);
            self.put(format!("/tpr/data/{}.index", name.path()), index);
        }

        let mut loose = |content: &[u8]| {
            let (key, data) = pack(&[content]);
            self.put(format!("/tpr/data/{}", key.path()), data);
            encoding.push((Key::of(content), key));
            (Key::of(content), content.len() as u32)
        };
        let (exe, dll, app) = (loose(format!("game {version}").as_bytes()), loose(b"library"), loose(b"mac"));
        let install = manifest::tests::install_bytes(
            &[("Wow.exe", exe.0, exe.1), ("Utils\\a.dll", dll.0, dll.1), ("UTILS\\b.dll", dll.0, dll.1), ("game.app", app.0, app.1)],
            &[("Windows", 1, &[0, 1, 2]), ("OSX", 1, &[3]), ("esES", 3, &[0, 1, 2, 3])],
        );
        // The last two entries exist nowhere, so asking for them would fail.
        let (extra, high_res) = (Key([1; 16]), Key([2; 16]));
        let mut list: Vec<_> = stored.iter().map(|(key, data)| (*key, data.len() as u64)).collect();
        list.extend([(extra, 5), (high_res, 5)]);
        let all: Vec<usize> = (0..list.len()).collect();
        let ours: Vec<usize> = all.iter().copied().filter(|i| *i != list.len() - 2).collect();
        let tags: [manifest::tests::Tag; 4] =
            [("Windows", 1, &all), ("esES", 3, &ours), ("enUS", 3, &[list.len() - 2]), ("HighRes", 0x4000, &[list.len() - 1])];
        let download = manifest::tests::download_bytes(&list, &tags);
        let encoding = manifest::tests::encoding_bytes(&encoding);
        let mut build = format!("root = {}\n", Key::of(&content(0)));
        for (name, content) in [("install", install), ("download", download), ("encoding", encoding)] {
            let (key, data) = pack(&[b"", &content]);
            build.push_str(&format!("{name} = {} {key}\n{name}-size = {} {}\n", Key::of(&content), content.len(), data.len()));
            self.put(format!("/tpr/data/{}", key.path()), data.clone());
            stored.push((key, data));
        }
        let build = self.put_file("config", build.into_bytes());
        let servers = self.put_file("config", format!("archives ={archives}\narchives-index-size ={sizes}\n").into_bytes());
        let keyring = self.put_file("config", b"key-1 = 1\n".to_vec());
        let versions = |keyring: String| {
            format!("Region!STRING:0|BuildConfig!HEX:16|CDNConfig!HEX:16|KeyRing!HEX:16|VersionsName!String:0\neu|{build}|{servers}|{keyring}|{version}\n")
        };
        self.put("/eu/wowf/versions".into(), versions(String::new()).into_bytes());
        self.put("/eu/wow/versions".into(), versions(keyring.to_string()).into_bytes());
        let cdns = format!("Name!STRING:0|Path!STRING:0|Hosts!STRING:0|Servers!STRING:0\neu|tpr|{}|\n", self.address);
        self.put("/eu/wowf/cdns".into(), cdns.into_bytes());
        *self.shared.stored.lock().unwrap() = stored;
    }

    /// The launcher's catalogue, with two games. One picture is missing.
    #[cfg(test)]
    pub(crate) fn publish_catalog(&self) {
        let picture = |text: &str| self.put_file("data", text.as_bytes().to_vec());
        let (one, two, logo) = (picture("cover a"), picture("cover b"), picture("logo a"));
        let lost = Key::of(b"lost");
        let fragment = format!(
            r#"{{"products": [
                {{"id": "A", "base": {{"key_art": "1", "logo": "3", "background": "4"}}}},
                {{"id": "B", "base": {{"key_art": "1", "types": {{"old": {{"key_art": "2"}}}}}}}}],
            "files": {{"default": {{
                "1": {{"name": "a.jpg", "hash": "{one}"}}, "2": {{"name": "b.PNG", "hash": "{two}"}},
                "3": {{"name": "c.png", "hash": "{logo}"}}, "4": {{"name": "d.jpg", "hash": "{lost}"}}}}}}}}"#
        );
        let fragment = self.put_file("data", fragment.into_bytes());
        let root = self.put_file("data", format!(r#"{{"fragments": [{{"hash": "{fragment}"}}]}}"#).into_bytes());
        let build = self.put_file("config", format!("root = {root}\n").into_bytes());
        let versions = format!("Region!STRING:0|BuildConfig!HEX:16\nPUB-3|{build}\n");
        self.put("/eu/catalogs/versions".into(), versions.into_bytes());
        let cdns = format!("Name!STRING:0|Path!STRING:0|Hosts!STRING:0\neu|tpr|{}\n", self.address);
        self.put("/eu/catalogs/cdns".into(), cdns.into_bytes());
    }
}

impl Shared {
    fn answer(&self, mut stream: TcpStream) {
        let mut lines = BufReader::new(stream.try_clone().unwrap()).lines().map_while(Result::ok);
        let Some(path) = lines.next().and_then(|line| line.split(' ').nth(1).map(str::to_owned)) else { return };
        let headers: Vec<String> = lines.take_while(|line| !line.is_empty()).map(|line| line.to_lowercase()).collect();
        let Some(data) = self.files.lock().unwrap().get(&path).cloned() else {
            let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            return;
        };
        let range = headers.iter().find_map(|line| line.strip_prefix("range: bytes=")?.split_once('-'));
        let (status, start, end) = match range {
            Some((start, end)) => ("206 Partial", start.parse().unwrap(), end.parse().map_or(data.len(), |end: usize| end + 1)),
            None => ("200 OK", 0, data.len()),
        };
        while range.is_some() && self.held.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_millis(10));
        }
        let mut body = &data[start..end];
        let head = format!(
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nContent-Range: bytes {start}-{}/{}\r\nConnection: close\r\n\r\n",
            body.len(), end.max(1) - 1, data.len()
        );
        if self.cut.lock().unwrap().as_mut().is_some_and(|seen| seen.insert(path)) {
            body = &body[..body.len() / 2];
        }
        self.sent.fetch_add(body.len(), Ordering::Relaxed);
        let _ = stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(body));
    }
}
