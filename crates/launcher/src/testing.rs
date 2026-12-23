//! Temporary folders and stand-in programs for tests.

use crate::login::Browser;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

pub struct Folder(PathBuf);

impl Folder {
    pub fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!("faro-test-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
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

pub fn script(folder: &Folder, name: &str, body: &str) -> PathBuf {
    let path = folder.path().join(name);
    fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
    path
}

pub const SAMPLE: &str = "EU-0123456789abcdef0123456789abcdef-123456";

/// A browser whose only page is at `address`. It leaves, and notes it in
/// `closed`, once that page is closed.
pub fn browser(folder: &Folder, address: &str) -> Browser {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port();
    let closed = folder.path().join("closed");
    let pages = format!("[ {{\n   \"id\": \"A1\",\n   \"url\": \"{address}\"\n}} ]");
    let note = closed.clone();
    std::thread::spawn(move || {
        for stream in server.incoming() {
            let Ok(mut stream) = stream else { break };
            let mut request = [0; 1024];
            let read = stream.read(&mut request).unwrap_or(0);
            if request[..read].starts_with(b"GET /json/close/A1 ") {
                fs::write(&note, "").unwrap();
            }
            let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{pages}", pages.len());
        }
    });
    let body = format!(
        "for a; do case $a in --user-data-dir=*) echo {port} > \"${{a#*=}}/DevToolsActivePort\";; esac; done\n\
         while [ ! -e '{}' ]; do sleep 0.02; done",
        closed.display()
    );
    Browser { program: script(folder, "browser", &body), flatpak: None }
}
