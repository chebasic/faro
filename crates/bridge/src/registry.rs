//! Battle.net's launch options for World of Warcraft.
//!
//! The registry path, value names and DPAPI entropy follow Waypoint (0BSD) and
//! Scuffle (MIT), which document them. See NOTICE.md.

use faro_ticket::{wipe, Region, Ticket};
use std::ffi::{c_void, CString};
use std::ptr::{null, null_mut};
use std::time::{SystemTime, UNIX_EPOCH};

type Handle = *mut c_void;

#[repr(C)]
struct Blob {
    size: u32,
    data: *mut u8,
}

#[link(name = "crypt32")]
extern "system" {
    fn CryptProtectData(
        input: *const Blob, description: *const u16, entropy: *const Blob, reserved: *const c_void,
        prompt: *const c_void, flags: u32, output: *mut Blob,
    ) -> i32;
    fn CryptUnprotectData(
        input: *const Blob, description: *mut *mut u16, entropy: *const Blob, reserved: *const c_void,
        prompt: *const c_void, flags: u32, output: *mut Blob,
    ) -> i32;
}

#[link(name = "advapi32")]
extern "system" {
    fn RegCreateKeyExA(
        key: Handle, path: *const i8, reserved: u32, class: *const i8, options: u32, access: u32,
        security: *const c_void, result: *mut Handle, disposition: *mut u32,
    ) -> i32;
    fn RegSetValueExA(key: Handle, name: *const i8, reserved: u32, kind: u32, data: *const u8, size: u32) -> i32;
    fn RegQueryValueExA(
        key: Handle, name: *const i8, reserved: *const u32, kind: *mut u32, data: *mut u8, size: *mut u32,
    ) -> i32;
    fn RegDeleteValueA(key: Handle, name: *const i8) -> i32;
    fn RegFlushKey(key: Handle) -> i32;
    fn RegCloseKey(key: Handle) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn LocalFree(memory: *mut c_void) -> *mut c_void;
}

const CURRENT_USER: isize = 0x8000_0001_u32 as i32 as isize;
const PATH: &str = "Software\\Blizzard Entertainment\\Battle.net\\Launch Options\\WoW";
const QUERY_AND_SET: u32 = 0x0001 | 0x0002;
const REG_SZ: u32 = 1;
const REG_BINARY: u32 = 3;
const FILE_NOT_FOUND: i32 = 2;
const NO_PROMPT: u32 = 1;
const ENTROPY: [u8; 16] =
    [0xc8, 0x76, 0xf4, 0xae, 0x4c, 0x95, 0x2e, 0xfe, 0xf2, 0xfa, 0x0f, 0x54, 0x19, 0xc0, 0x9c, 0x43];

type Outcome<T = ()> = Result<T, &'static str>;

/// Memory DPAPI allocated, overwritten before it is freed.
struct Protected(Blob);

impl Protected {
    fn bytes(&self) -> &[u8] {
        if self.0.data.is_null() {
            return &[];
        }
        unsafe { std::slice::from_raw_parts(self.0.data, self.0.size as usize) }
    }
}

impl Drop for Protected {
    fn drop(&mut self) {
        if !self.0.data.is_null() {
            unsafe {
                wipe(std::slice::from_raw_parts_mut(self.0.data, self.0.size as usize));
                LocalFree(self.0.data.cast());
            }
        }
    }
}

fn crypt(data: &[u8], protect: bool) -> Outcome<Protected> {
    let input = Blob { size: data.len() as u32, data: data.as_ptr().cast_mut() };
    let entropy = Blob { size: ENTROPY.len() as u32, data: ENTROPY.as_ptr().cast_mut() };
    let mut output = Blob { size: 0, data: null_mut() };
    let done = unsafe {
        if protect {
            CryptProtectData(&input, null(), &entropy, null(), null(), NO_PROMPT, &mut output)
        } else {
            CryptUnprotectData(&input, null_mut(), &entropy, null(), null(), NO_PROMPT, &mut output)
        }
    };
    let output = Protected(output);
    if done == 0 {
        return Err(if protect { "could not protect the ticket" } else { "could not read the ticket back" });
    }
    Ok(output)
}

struct Key(Handle);

impl Key {
    fn open() -> Outcome<Self> {
        let path = name(PATH);
        let mut key = null_mut();
        let status = unsafe {
            RegCreateKeyExA(
                CURRENT_USER as Handle, path.as_ptr().cast(), 0, null(), 0, QUERY_AND_SET, null(), &mut key, null_mut(),
            )
        };
        if status == 0 { Ok(Self(key)) } else { Err("could not open the registry") }
    }

    fn set(&self, value: &str, kind: u32, data: &[u8]) -> Outcome {
        let value = name(value);
        let status = unsafe {
            RegSetValueExA(self.0, value.as_ptr().cast(), 0, kind, data.as_ptr(), data.len() as u32)
        };
        if status == 0 { Ok(()) } else { Err("could not write the registry") }
    }

    fn set_text(&self, value: &str, text: &str) -> Outcome {
        self.set(value, REG_SZ, name(text).as_bytes_with_nul())
    }

    fn remove(&self, value: &str) -> Outcome {
        let value = name(value);
        match unsafe { RegDeleteValueA(self.0, value.as_ptr().cast()) } {
            0 | FILE_NOT_FOUND => Ok(()),
            _ => Err("could not clear the registry"),
        }
    }

    fn ticket(&self) -> Outcome<Ticket> {
        let mut data = [0u8; 8192];
        let (mut size, mut kind) = (data.len() as u32, 0);
        let value = name("WEB_TOKEN");
        let status = unsafe {
            RegQueryValueExA(self.0, value.as_ptr().cast(), null(), &mut kind, data.as_mut_ptr(), &mut size)
        };
        if status != 0 || kind != REG_BINARY {
            return Err("no ticket stored");
        }
        let plain = crypt(&data[..size as usize], false)?;
        std::str::from_utf8(plain.bytes()).ok().and_then(Ticket::parse).ok_or("the stored ticket is damaged")
    }

    fn flush(&self) -> Outcome {
        if unsafe { RegFlushKey(self.0) } == 0 { Ok(()) } else { Err("could not save the registry") }
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        unsafe { RegCloseKey(self.0) };
    }
}

fn name(text: &str) -> CString {
    CString::new(text).expect("constant and validated text holds no NUL")
}

pub fn store(ticket: &Ticket, region: Region) -> Outcome {
    let protected = crypt(ticket.expose().as_bytes(), true)?;
    let key = Key::open()?;
    // The previous ticket goes first and the new one comes last, so a failure
    // in between never leaves a ticket next to another sign-in's settings.
    key.remove("WEB_TOKEN")?;
    // Without a chosen WoW account the game asks for one.
    key.remove("GAME_ACCOUNT")?;
    key.set_text("REGION", region.code())?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_err(|_| "the clock is wrong")?;
    key.set_text("ACCOUNT_TS", &now.as_secs().to_string())?;
    let written = key.set("WEB_TOKEN", REG_BINARY, protected.bytes()).and_then(|()| match key.ticket() {
        Ok(stored) if stored == *ticket => key.flush(),
        Ok(_) => Err("the stored ticket differs"),
        Err(reason) => Err(reason),
    });
    if written.is_err() {
        let _ = key.remove("WEB_TOKEN");
    }
    written
}

pub fn probe() -> Outcome {
    Key::open()?.ticket().map(drop)
}

pub fn clear() -> Outcome {
    let key = Key::open()?;
    key.remove("WEB_TOKEN")?;
    key.flush()
}
