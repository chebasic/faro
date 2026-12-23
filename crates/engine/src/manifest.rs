//! A build's three lists: which files go loose in the game's folder
//! (install), which go in the game's storage (download), and which encoded
//! file holds each content (encoding).

use crate::key::Key;
use crate::{Outcome, fail};
use std::collections::BTreeMap;

/// Tags of this type mark optional packages, such as the HighRes textures.
const OPTIONAL: u16 = 0x4000;

pub struct Loose {
    /// As Blizzard writes it, with `\` between folders.
    pub path: String,
    pub content: Key,
    pub size: u64,
}

/// Reads big-endian fields, failing at the end of the data.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn bytes(&mut self, count: usize) -> Outcome<&'a [u8]> {
        let Some((head, tail)) = self.0.split_at_checked(count) else { return fail("Lista de archivos incompleta") };
        self.0 = tail;
        Ok(head)
    }

    fn number(&mut self, bytes: usize) -> Outcome<usize> {
        Ok(self.bytes(bytes)?.iter().fold(0, |n, b| n << 8 | *b as usize))
    }

    fn string(&mut self) -> Outcome<&'a str> {
        let end = self.0.iter().position(|b| *b == 0).unwrap_or(self.0.len());
        let text = std::str::from_utf8(self.bytes(end)?);
        self.bytes(1)?;
        text.or_else(|_| fail("Lista de archivos con un nombre ilegible"))
    }

    /// One bit per entry: those that some chosen tag of every chosen type
    /// marks, without the optional packages nobody chose.
    fn selection(&mut self, tags: usize, entries: usize, chosen: &[&str]) -> Outcome<Vec<u8>> {
        let width = entries.div_ceil(8);
        let mut types: BTreeMap<u16, Vec<u8>> = BTreeMap::new();
        let mut selected = vec![0xff; width];
        for _ in 0..tags {
            let name = self.string()?;
            let kind = self.number(2)? as u16;
            let mask = self.bytes(width)?;
            let wanted = chosen.contains(&name);
            if kind & OPTIONAL != 0 {
                if !wanted {
                    selected.iter_mut().zip(mask).for_each(|(all, bits)| *all &= !bits);
                }
            } else if wanted {
                let any = types.entry(kind).or_insert_with(|| vec![0; width]);
                any.iter_mut().zip(mask).for_each(|(any, bits)| *any |= bits);
            }
        }
        for any in types.values() {
            selected.iter_mut().zip(any).for_each(|(all, bits)| *all &= bits);
        }
        Ok(selected)
    }
}

fn is_set(mask: &[u8], position: usize) -> bool {
    mask[position / 8] & (0x80 >> (position % 8)) != 0
}

pub fn install(data: &[u8], chosen: &[&str]) -> Outcome<Vec<Loose>> {
    let mut reader = Reader(data);
    if reader.bytes(4)? != b"IN\x01\x10" {
        return fail("Lista de instalación con un formato nuevo");
    }
    let (tags, entries) = (reader.number(2)?, reader.number(4)?);
    let selected = reader.selection(tags, entries, chosen)?;
    let mut found = Vec::new();
    for position in 0..entries {
        let path = reader.string()?.to_owned();
        let (content, size) = (Key::read(reader.bytes(16)?), reader.number(4)? as u64);
        if is_set(&selected, position) {
            found.push(Loose { path, content, size });
        }
    }
    Ok(found)
}

/// The encoded key and size of every file to store.
pub fn download(data: &[u8], chosen: &[&str]) -> Outcome<Vec<(Key, u64)>> {
    let mut reader = Reader(data);
    let head = reader.bytes(5)?;
    let version = head[2];
    if &head[..2] != b"DL" || !(1..=3).contains(&version) || head[3] != 16 || head[4] > 1 {
        return fail("Lista de descarga con un formato nuevo");
    }
    let (entries, tags) = (reader.number(4)?, reader.number(2)?);
    let flags = if version >= 2 { reader.number(1)? } else { 0 };
    if version >= 3 {
        reader.bytes(4)?;
    }
    let stride = 22 + 4 * head[4] as usize + flags;
    let rows = reader.bytes(entries * stride)?;
    let selected = reader.selection(tags, entries, chosen)?;
    let rows = rows.chunks(stride).enumerate().filter(|(position, _)| is_set(&selected, *position));
    Ok(rows.map(|(_, row)| (Key::read(row), row[16..21].iter().fold(0, |n, b| n << 8 | *b as u64))).collect())
}

/// Finds the encoded key of each content key.
pub struct Encoding<'a> {
    index: &'a [u8],
    pages: &'a [u8],
    page: usize,
}

impl<'a> Encoding<'a> {
    pub fn parse(data: &'a [u8]) -> Outcome<Self> {
        let mut reader = Reader(data);
        if reader.bytes(5)? != b"EN\x01\x10\x10" {
            return fail("Tabla de contenidos con un formato nuevo");
        }
        let page = reader.number(2)? * 1024;
        reader.bytes(2)?;
        let count = reader.number(4)?;
        reader.bytes(5)?;
        let specs = reader.number(4)?;
        reader.bytes(specs)?;
        Ok(Self { index: reader.bytes(count * 32)?, pages: reader.bytes(count * page)?, page })
    }

    pub fn find(&self, content: Key) -> Outcome<Key> {
        let missing = || fail(format!("La build no dice dónde está {content}"));
        // Each index row starts with the first key of its page.
        let (mut low, mut high) = (0, self.index.len() / 32);
        while low < high {
            let middle = (low + high) / 2;
            if self.index[middle * 32..][..16] <= content.0[..] { low = middle + 1 } else { high = middle }
        }
        if low == 0 {
            return missing();
        }
        let mut reader = Reader(&self.pages[(low - 1) * self.page..][..self.page]);
        while let Ok(count @ 1..) = reader.number(1) {
            reader.bytes(5)?;
            let key = reader.bytes(16)?;
            let encoded = reader.bytes(16 * count)?;
            if key == content.0 {
                return Ok(Key::read(encoded));
            }
        }
        missing()
    }
}

#[cfg(any(test, feature = "testing"))]
#[cfg_attr(not(test), allow(unused_imports, dead_code))]
pub mod tests {
    use super::*;

    /// Name, type and the entries it marks.
    pub type Tag<'a> = (&'a str, u16, &'a [usize]);

    fn tag_bytes(tags: &[Tag], entries: usize) -> Vec<u8> {
        let mut out = Vec::new();
        for (name, kind, marked) in tags {
            out.extend(name.as_bytes());
            out.push(0);
            out.extend(kind.to_be_bytes());
            let mut mask = vec![0u8; entries.div_ceil(8)];
            marked.iter().for_each(|i| mask[i / 8] |= 0x80 >> (i % 8));
            out.extend(mask);
        }
        out
    }

    pub fn install_bytes(files: &[(&str, Key, u32)], tags: &[Tag]) -> Vec<u8> {
        let mut out = b"IN\x01\x10".to_vec();
        out.extend((tags.len() as u16).to_be_bytes());
        out.extend((files.len() as u32).to_be_bytes());
        out.extend(tag_bytes(tags, files.len()));
        for (path, key, size) in files {
            out.extend(path.as_bytes());
            out.push(0);
            out.extend(key.0);
            out.extend(size.to_be_bytes());
        }
        out
    }

    pub fn download_bytes(files: &[(Key, u64)], tags: &[Tag]) -> Vec<u8> {
        let mut out = b"DL\x01\x10\x00".to_vec();
        out.extend((files.len() as u32).to_be_bytes());
        out.extend((tags.len() as u16).to_be_bytes());
        for (key, size) in files {
            out.extend(key.0);
            out.extend(&size.to_be_bytes()[3..]);
            out.push(0);
        }
        out.extend(tag_bytes(tags, files.len()));
        out
    }

    pub fn encoding_bytes(files: &[(Key, Key)]) -> Vec<u8> {
        let mut files = files.to_vec();
        files.sort();
        let pages: Vec<_> = files.chunks(26).collect(); // 39 bytes each in 1 KiB pages
        let mut out = b"EN\x01\x10\x10\x00\x01\x00\x01".to_vec();
        out.extend((pages.len() as u32).to_be_bytes());
        out.extend([0; 5]);
        out.extend(1u32.to_be_bytes());
        out.push(0);
        let mut body = Vec::new();
        for page in pages {
            let mut bytes = Vec::new();
            for (content, encoded) in page {
                bytes.extend([1, 0, 0, 0, 0, 0]);
                bytes.extend(content.0);
                bytes.extend(encoded.0);
            }
            bytes.resize(1024, 0);
            out.extend(page[0].0.0);
            out.extend(Key::of(&bytes).0);
            body.extend(bytes);
        }
        [out, body].concat()
    }

    #[test]
    fn optional_packages_need_their_tag() {
        let files: Vec<_> = (0..4).map(|i| (Key([i; 16]), 100 + i as u64)).collect();
        let tags: [Tag; 5] =
            [("Windows", 1, &[0, 1, 3]), ("OSX", 1, &[2]), ("enUS", 3, &[0, 3]), ("esES", 3, &[1, 3]), ("HighRes", OPTIONAL, &[3])];
        let data = download_bytes(&files, &tags);
        let sizes = |chosen: &[&str]| download(&data, chosen).unwrap().iter().map(|f| f.1).collect::<Vec<_>>();
        assert_eq!(sizes(&["Windows", "enUS"]), [100]);
        assert_eq!(sizes(&["Windows", "esES", "HighRes"]), [101, 103]);
        assert!(download(&data[..data.len() - 1], &["Windows"]).is_err());
    }

    #[test]
    fn lists_loose_files() {
        let data = install_bytes(&[("Wow.exe", Key([1; 16]), 5), ("a.app", Key([2; 16]), 6)], &[("Windows", 1, &[0])]);
        let found = install(&data, &["Windows"]).unwrap();
        assert_eq!((found.len(), found[0].path.as_str(), found[0].size), (1, "Wow.exe", 5));
    }

    #[test]
    fn finds_encoded_keys_in_any_page() {
        let files: Vec<_> = (0..100u8).map(|i| (Key([i * 2 + 1; 16]), Key([i; 16]))).collect();
        let data = encoding_bytes(&files);
        let table = Encoding::parse(&data).unwrap();
        assert!(files.iter().all(|(content, encoded)| table.find(*content).unwrap() == *encoded));
        for absent in [0, 52, 255] {
            assert!(table.find(Key([absent; 16])).is_err());
        }
    }
}
