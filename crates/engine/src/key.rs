//! Blizzard names everything by an MD5.

use crate::{Outcome, fail};
use std::fmt;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Key(pub [u8; 16]);

impl Key {
    pub fn of(data: &[u8]) -> Self {
        Self(md5::compute(data).0)
    }

    pub fn parse(text: &str) -> Outcome<Self> {
        let mut key = [0; 16];
        if text.len() != 32 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
            return fail(format!("Clave no válida en los datos de Blizzard: {text:?}"));
        }
        for (byte, pair) in key.iter_mut().zip(text.as_bytes().chunks(2)) {
            *byte = u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap();
        }
        Ok(Self(key))
    }

    /// Takes the first 16 bytes. The caller has checked the length.
    pub fn read(data: &[u8]) -> Self {
        Self(data[..16].try_into().unwrap())
    }

    /// What local indexes keep of a key.
    pub fn prefix(&self) -> [u8; 9] {
        self.0[..9].try_into().unwrap()
    }

    /// Where servers and `Data/config` keep a file.
    pub fn path(&self) -> String {
        let hex = self.to_string();
        format!("{}/{}/{hex}", &hex[..2], &hex[2..4])
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}
