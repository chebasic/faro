//! The game's local storage, `Data/data`:
//!
//! - `data.NNN`: segments of up to 1 GiB. 16 segment headers, then files
//!   exactly as the server sent them, each after a 30-byte header.
//! - `XXYYYYYYYY.idx`: 16 indexes (bucket XX, generation YYYYYYYY) from the
//!   first 9 bytes of a key to its place.
//!
//! Faro only adds. New files go after everything else, and a journal of its
//! own lists them until new indexes do. The journal never names a file before
//! it is safely on disk, so a power cut costs a few megabytes at most.
//!
//! The indexes belong to the game as well: it moves files and writes new
//! generations. They are read anew every time, never assumed.

use crate::key::Key;
use crate::{Outcome, blte, fail, sync_folder};
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};

const HEADER: usize = 30;
const SEGMENT_HEADERS: usize = 16 * HEADER;
const SEGMENT: u64 = 1 << 30;
const SEGMENTS: u16 = 1023;
const ROW: usize = 18;
/// The journal catches up each time this much is waiting.
const BATCH: u64 = 64 << 20;

type Prefix = [u8; 9];

/// Where a file is. `size` counts its header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Place {
    segment: u16,
    offset: u32,
    size: u32,
}

impl Place {
    fn end(&self) -> u64 {
        self.offset as u64 + self.size as u64
    }
}

pub struct Store {
    folder: PathBuf,
    journal: PathBuf,
    files: HashMap<Prefix, Place>,
    generations: [u32; 16],
    /// Segment headers derive from it.
    base: [u8; 16],
    open: Option<Open>,
    /// Journal rows for data not yet synced.
    waiting: Vec<u8>,
    unsynced: u64,
}

struct Open {
    segment: u16,
    end: u64,
    file: File,
}

impl Store {
    /// With `repair`, damaged indexes are rebuilt from the segments.
    pub fn open(folder: PathBuf, journal: PathBuf, repair: bool) -> Outcome<Self> {
        fs::create_dir_all(&folder)?;
        let mut store = Self {
            folder,
            journal,
            files: HashMap::new(),
            generations: [0; 16],
            base: [0; 16],
            open: None,
            waiting: Vec::new(),
            unsynced: 0,
        };
        let (indexes, segments) = store.scan()?;
        let journal = match fs::read(&store.journal) {
            Err(error) if error.kind() == ErrorKind::NotFound => Vec::new(),
            other => other?,
        };
        let started = Journal::read(&journal);
        let unpublished = indexes.is_empty() && (started.is_some() || segments.is_empty());
        if !unpublished {
            for (bucket, generation) in &indexes {
                store.generations[*bucket] = *generation;
            }
            if let Err(error) = store.load(indexes.len()) {
                if !repair {
                    return Err(error);
                }
                store.files.clear();
                store.salvage(&segments)?;
            }
        }
        let head = store.head(0).ok();
        store.base = match (&started, head) {
            (Some(journal), _) if unpublished => journal.base,
            (_, Some(head)) if is_header(&head[..HEADER], 0, 0) => reversed(&head[..16]),
            _ => {
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
                Key::of(format!("{now:?} {}", std::process::id()).as_bytes()).0
            }
        };
        if let Some(journal) = started {
            store.replay(journal)?;
        }
        if unpublished {
            // Nobody but Faro has written here, so what the journal does not
            // name is an unfinished write.
            for segment in segments {
                let files = store.files.values().filter(|place| place.segment == segment);
                match files.map(Place::end).max() {
                    Some(end) => OpenOptions::new().write(true).open(store.segment(segment))?.set_len(end)?,
                    None => fs::remove_file(store.segment(segment))?,
                }
            }
        }
        Ok(store)
    }

    pub fn has(&self, key: Key) -> bool {
        self.files.contains_key(&key.prefix())
    }

    pub fn read(&self, key: Key) -> Outcome<Vec<u8>> {
        let Some(place) = self.files.get(&key.prefix()) else { return fail(format!("Falta {key} en el juego")) };
        let mut data = vec![0; place.size as usize];
        File::open(self.segment(place.segment))?.read_exact_at(&mut data, place.offset as u64)?;
        if !is_header_of(&data, &key.prefix(), *place) {
            return fail(format!("{key} está dañado"));
        }
        data.drain(..HEADER);
        blte::verify(&data, key)?;
        Ok(data)
    }

    /// Files in the order they are on disk, to read them without jumping.
    pub fn sort_by_place(&self, keys: &mut [Key]) {
        keys.sort_by_key(|key| self.files.get(&key.prefix()).map(|place| (place.segment, place.offset)));
    }

    /// Stops trusting a file, so that it can be added again.
    pub fn forget(&mut self, key: Key) -> Outcome {
        self.start_journal()?;
        self.files.remove(&key.prefix());
        self.waiting.extend(Journal::row(key, Place { segment: 0, offset: 0, size: 0 }));
        Ok(())
    }

    /// Adds a file exactly as the server sent it. The caller has verified it.
    pub fn add(&mut self, key: Key, data: &[u8]) -> Outcome {
        if self.has(key) {
            return Ok(());
        }
        let size = (HEADER + data.len()) as u64;
        if size > SEGMENT - SEGMENT_HEADERS as u64 {
            return fail(format!("{key} es demasiado grande"));
        }
        self.start_journal()?;
        self.make_room(size)?;
        let open = self.open.as_mut().unwrap();
        let place = Place { segment: open.segment, offset: open.end as u32, size: size as u32 };
        let bytes = [&header(&short(key), place, 0)[..], data].concat();
        if let Err(error) = open.file.write_all_at(&bytes, open.end) {
            let _ = open.file.set_len(open.end);
            return Err(error.into());
        }
        open.end += size;
        self.files.insert(key.prefix(), place);
        self.waiting.extend(Journal::row(key, place));
        self.unsynced += size;
        if self.unsynced >= BATCH { self.save() } else { Ok(()) }
    }

    /// Makes everything added so far survive a power cut.
    pub fn save(&mut self) -> Outcome {
        if self.waiting.is_empty() {
            return Ok(());
        }
        if let Some(open) = &self.open {
            open.file.sync_data()?;
        }
        sync_folder(&self.folder)?;
        let mut journal = OpenOptions::new().append(true).open(&self.journal)?;
        let end = journal.seek(SeekFrom::End(0))?;
        if let Err(error) = journal.write_all(&self.waiting).and_then(|()| journal.sync_data()) {
            let _ = journal.set_len(end);
            return Err(error.into());
        }
        self.waiting.clear();
        self.unsynced = 0;
        Ok(())
    }

    /// Writes the next generation of indexes, from which the game reads.
    pub fn publish(&mut self) -> Outcome {
        self.save()?;
        self.open = None;
        let mut buckets: Vec<Vec<(Prefix, Place)>> = vec![Vec::new(); 16];
        for (key, place) in &self.files {
            buckets[bucket(key)].push((*key, *place));
        }
        for segment in self.scan()?.1 {
            let mut head = self.head(segment)?;
            for (slot, bucket) in buckets.iter_mut().enumerate() {
                let bytes = &mut head[slot * HEADER..][..HEADER];
                let offset = (slot * HEADER) as u32;
                if bytes.iter().all(|b| *b == 0) {
                    bytes.copy_from_slice(&segment_header(&self.base, segment, slot));
                    let file = OpenOptions::new().write(true).open(self.segment(segment))?;
                    file.write_all_at(bytes, offset as u64)?;
                    file.sync_data()?;
                }
                let key = reversed(&bytes[..16])[..9].try_into().unwrap();
                bucket.push((key, Place { segment, offset, size: HEADER as u32 }));
            }
        }
        // The game's map of free space describes the old indexes. It makes a
        // new one when there is none.
        remove(&self.folder.join("shmem"))?;
        for (bucket, mut rows) in buckets.into_iter().enumerate() {
            rows.sort_by_key(|(key, place)| (*key, place.segment, place.offset));
            let generation = self.generations[bucket] + 1;
            crate::write_file(&self.index(bucket, generation), &index_file(bucket, &rows))?;
            self.generations[bucket] = generation;
        }
        for (bucket, generation) in self.index_files()? {
            if generation < self.generations[bucket] {
                remove(&self.index(bucket, generation))?;
            }
        }
        remove(&self.journal)?;
        sync_folder(&self.folder)
    }

    fn segment(&self, number: u16) -> PathBuf {
        self.folder.join(format!("data.{number:03}"))
    }

    fn index(&self, bucket: usize, generation: u32) -> PathBuf {
        self.folder.join(format!("{bucket:02x}{generation:08x}.idx"))
    }

    /// The 16 segment headers. Zeros where there is nothing.
    fn head(&self, segment: u16) -> Outcome<[u8; SEGMENT_HEADERS]> {
        let mut head = Vec::new();
        File::open(self.segment(segment))?.take(SEGMENT_HEADERS as u64).read_to_end(&mut head)?;
        head.resize(SEGMENT_HEADERS, 0);
        Ok(head.try_into().unwrap())
    }

    fn index_files(&self) -> Outcome<Vec<(usize, u32)>> {
        let mut found = Vec::new();
        for entry in fs::read_dir(&self.folder)? {
            let name = entry?.file_name().into_string().unwrap_or_default();
            let Some(name) = name.strip_suffix(".idx").filter(|name| name.len() == 10 && name.is_ascii()) else { continue };
            if let (Ok(bucket @ 0..16), Ok(generation)) =
                (usize::from_str_radix(&name[..2], 16), u32::from_str_radix(&name[2..], 16))
            {
                found.push((bucket, generation));
            }
        }
        Ok(found)
    }

    /// The newest index of each bucket, and every segment in order.
    fn scan(&self) -> Outcome<(HashMap<usize, u32>, Vec<u16>)> {
        let mut indexes = HashMap::new();
        for (bucket, generation) in self.index_files()? {
            let newest = indexes.entry(bucket).or_insert(generation);
            *newest = generation.max(*newest);
        }
        let mut segments = Vec::new();
        for entry in fs::read_dir(&self.folder)? {
            let name = entry?.file_name().into_string().unwrap_or_default();
            segments.extend(name.strip_prefix("data.").and_then(|number| number.parse::<u16>().ok()));
        }
        segments.sort();
        Ok((indexes, segments))
    }

    fn load(&mut self, found: usize) -> Outcome {
        let damaged = || fail("Los índices del juego están dañados. Repáralo con «verificar»");
        if found != 16 {
            return damaged();
        }
        let mut lengths = HashMap::new();
        for bucket in 0..16 {
            let data = fs::read(self.index(bucket, self.generations[bucket]))?;
            let Some(rows) = index_rows(&data, bucket) else { return damaged() };
            for (key, place) in rows {
                let Some(place) = place else {
                    self.files.remove(&key);
                    continue;
                };
                // Segment headers are read from the segments when publishing.
                if place.size as usize <= HEADER {
                    continue;
                }
                let length = *lengths
                    .entry(place.segment)
                    .or_insert_with(|| fs::metadata(self.segment(place.segment)).map_or(0, |data| data.len()));
                if place.end() <= length {
                    self.files.insert(key, place);
                }
            }
        }
        Ok(())
    }

    /// Finds files by walking the segments from header to header.
    fn salvage(&mut self, segments: &[u16]) -> Outcome {
        for &segment in segments {
            let file = File::open(self.segment(segment))?;
            let length = file.metadata()?.len();
            let mut offset = SEGMENT_HEADERS as u64;
            while offset + HEADER as u64 <= length.min(SEGMENT) {
                let mut bytes = [0; HEADER];
                file.read_exact_at(&mut bytes, offset)?;
                let size = u32::from_le_bytes(bytes[16..20].try_into().unwrap());
                let place = Place { segment, offset: offset as u32, size };
                if size as usize <= HEADER || place.end() > length || !is_header(&bytes, segment, offset as u32) {
                    break;
                }
                self.files.insert(reversed(&bytes[..16])[..9].try_into().unwrap(), place);
                offset = place.end();
            }
        }
        Ok(())
    }

    fn replay(&mut self, journal: Journal) -> Outcome {
        // The same indexes as when the journal began: only Faro has written.
        let undisturbed = journal.generations == self.generations;
        for (key, place) in &journal.rows {
            let prefix = key.prefix();
            if place.size == 0 {
                self.files.remove(&prefix);
            } else if self.files.get(&prefix) != Some(place) {
                let before = self.files.insert(prefix, *place);
                let there = fs::metadata(self.segment(place.segment)).is_ok_and(|data| data.len() >= place.end());
                if !there || (!undisturbed && self.read(*key).is_err()) {
                    match before {
                        Some(before) => self.files.insert(prefix, before),
                        None => self.files.remove(&prefix),
                    };
                }
            }
        }
        // Rows after a torn one were never confirmed.
        OpenOptions::new().write(true).open(&self.journal)?.set_len(journal.length)?;
        Ok(())
    }

    fn start_journal(&self) -> Outcome {
        if self.journal.exists() {
            return Ok(());
        }
        crate::write_file(&self.journal, &Journal::start(&self.base, &self.generations))
    }

    /// Opens the last segment, or a new one when `size` more does not fit.
    fn make_room(&mut self, size: u64) -> Outcome {
        if self.open.is_none() {
            if let Some(segment) = self.scan()?.1.last().copied() {
                let file = OpenOptions::new().read(true).write(true).open(self.segment(segment))?;
                self.open = Some(Open { segment, end: file.metadata()?.len().max(SEGMENT_HEADERS as u64), file });
            }
        }
        if self.open.as_ref().is_some_and(|open| open.end + size <= SEGMENT) {
            return Ok(());
        }
        let segment = self.open.as_ref().map_or(0, |open| open.segment + 1);
        if segment >= SEGMENTS {
            return fail("El juego no admite más datos. Hay que instalarlo de nuevo");
        }
        self.save()?;
        let file = OpenOptions::new().read(true).write(true).create_new(true).open(self.segment(segment))?;
        let head: Vec<u8> = (0..16).flat_map(|slot| segment_header(&self.base, segment, slot)).collect();
        file.write_all_at(&head, 0)?;
        self.open = Some(Open { segment, end: head.len() as u64, file });
        Ok(())
    }
}

/// What Faro has added since the last indexes: a start with the storage's base
/// key and the generations then current, and a row for each file. A row of
/// size 0 means the file is no longer trusted.
struct Journal {
    base: [u8; 16],
    generations: [u32; 16],
    rows: Vec<(Key, Place)>,
    length: u64,
}

impl Journal {
    const NAME: &[u8; 8] = b"FARO-J1\n";
    const START: usize = 8 + 16 + 64 + 4;
    const ROW: usize = 16 + 2 + 4 + 4 + 4;

    fn start(base: &[u8; 16], generations: &[u32; 16]) -> Vec<u8> {
        let mut out = [&Self::NAME[..], base].concat();
        generations.iter().for_each(|generation| out.extend(generation.to_le_bytes()));
        out.extend(hash(&out).to_le_bytes());
        out
    }

    fn row(key: Key, place: Place) -> [u8; Self::ROW] {
        let mut row = [0; Self::ROW];
        row[..16].copy_from_slice(&key.0);
        row[16..18].copy_from_slice(&place.segment.to_le_bytes());
        row[18..22].copy_from_slice(&place.offset.to_le_bytes());
        row[22..26].copy_from_slice(&place.size.to_le_bytes());
        let sum = hash(&row[..26]).to_le_bytes();
        row[26..].copy_from_slice(&sum);
        row
    }

    fn read(data: &[u8]) -> Option<Self> {
        let number = |bytes: &[u8]| u32::from_le_bytes(bytes[..4].try_into().unwrap());
        let sound = |bytes: &[u8]| hash(&bytes[..bytes.len() - 4]) == number(&bytes[bytes.len() - 4..]);
        let start = data.get(..Self::START).filter(|start| start.starts_with(Self::NAME) && sound(start))?;
        let rows: Vec<_> = data[Self::START..]
            .as_chunks::<{ Self::ROW }>()
            .0
            .iter()
            .take_while(|row| sound(&row[..]))
            .map(|row| {
                let segment = u16::from_le_bytes([row[16], row[17]]);
                (Key::read(&row[..]), Place { segment, offset: number(&row[18..]), size: number(&row[22..]) })
            })
            .collect();
        Some(Self {
            base: start[8..24].try_into().unwrap(),
            generations: std::array::from_fn(|i| number(&start[24 + 4 * i..])),
            length: (Self::START + rows.len() * Self::ROW) as u64,
            rows,
        })
    }
}

fn remove(path: &Path) -> Outcome {
    match fs::remove_file(path) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(error.into()),
        _ => Ok(()),
    }
}

fn reversed(bytes: &[u8]) -> [u8; 16] {
    let mut key: [u8; 16] = bytes.try_into().unwrap();
    key.reverse();
    key
}

/// File headers carry only the part of the key that indexes keep.
fn short(key: Key) -> [u8; 16] {
    let mut short = [0; 16];
    short[..9].copy_from_slice(&key.0[..9]);
    short
}

fn bucket(key: &[u8]) -> usize {
    let mixed = key[..9].iter().fold(0, |all, byte| all ^ byte);
    ((mixed >> 4) ^ (mixed & 15)) as usize
}

/// The header before a file: reversed key, size, flags and two checksums, the
/// second one tied to its place.
fn header(key: &[u8; 16], place: Place, flags: u8) -> [u8; HEADER] {
    const SALT: [u32; 16] = [
        0x049396b8, 0x72a82a9b, 0xee626cca, 0x9917754f, 0x15de40b1, 0xf5a8a9b6, 0x421eac7e, 0xa9d55c9a, 0x317fd40c,
        0x04faf80d, 0x3d6be971, 0x52933cfd, 0x27f64b7d, 0xc6f5c11b, 0xd5757e3a, 0x6c388745,
    ];
    let mut out = [0; HEADER];
    out[..16].copy_from_slice(&reversed(key));
    out[16..20].copy_from_slice(&place.size.to_le_bytes());
    out[20] = flags;
    let sum = lookup3(&out[..22], 0x3d6be971, 0).0;
    out[22..26].copy_from_slice(&sum.to_le_bytes());
    let address = (place.segment as u32) << 30 | place.offset;
    let after = address.wrapping_add(HEADER as u32);
    let salted = (SALT[after as usize & 15] ^ after).to_le_bytes();
    let mut folded = [0u8; 4];
    (0..26).for_each(|i| folded[i & 3] ^= out[i]);
    for i in 26..HEADER {
        out[i] = folded[i & 3] ^ salted[(address as usize + i) & 3];
    }
    out
}

fn is_header(bytes: &[u8], segment: u16, offset: u32) -> bool {
    let size = u32::from_le_bytes(bytes[16..20].try_into().unwrap());
    header(&reversed(&bytes[..16]), Place { segment, offset, size }, bytes[20]) == bytes[..HEADER]
}

/// Whether a file's bytes start with its own header. Battle.net writes some
/// headers with the full key.
fn is_header_of(bytes: &[u8], key: &Prefix, place: Place) -> bool {
    bytes.len() > HEADER
        && is_header(bytes, place.segment, place.offset)
        && reversed(&bytes[..16])[..9] == key[..]
        && bytes[16..20] == place.size.to_le_bytes()
}

/// One of the 16 headers a segment starts with. Its key is made so that the
/// game looks for header N in bucket N.
fn segment_header(base: &[u8; 16], segment: u16, slot: usize) -> [u8; HEADER] {
    let mut key = *base;
    key[1..3].copy_from_slice(&segment.to_le_bytes());
    key[0] = (0..=255).find(|first| {
        key[0] = *first;
        (bucket(&key) + 1) & 15 == slot
    }).unwrap();
    header(&key, Place { segment, offset: (slot * HEADER) as u32, size: HEADER as u32 }, 1)
}

fn index_file(bucket: usize, rows: &[(Prefix, Place)]) -> Vec<u8> {
    let mut head = vec![7, 0, bucket as u8, 0, 4, 5, 9, 30];
    head.extend(((SEGMENTS as u64) << 30).to_le_bytes());
    let mut out = [&16u32.to_le_bytes()[..], &hash(&head).to_le_bytes(), &head, &[0; 16]].concat();
    out.reserve(rows.len() * ROW + (1 << 17));
    let mut sum = (0, 0);
    for (key, place) in rows {
        let address = (place.segment as u64) << 30 | place.offset as u64;
        let mut row = [0; ROW];
        row[..9].copy_from_slice(key);
        row[9..14].copy_from_slice(&address.to_be_bytes()[3..]);
        row[14..].copy_from_slice(&place.size.to_le_bytes());
        sum = lookup3(&row, sum.0, sum.1);
        out.extend(row);
    }
    out[32..36].copy_from_slice(&((rows.len() * ROW) as u32).to_le_bytes());
    out[36..40].copy_from_slice(&sum.0.to_le_bytes());
    // The game notes its changes from the next 4 KiB boundary on, and refuses
    // the storage unless 0x7800 bytes follow it.
    let size = (out.len().next_multiple_of(0x1000) + 0x7800).next_multiple_of(0x10000);
    out.resize(size, 0);
    out
}

/// An index's rows, then the changes the game has noted after them. `None` as
/// a place means the file is gone. `None` as a whole, that the index is bad.
fn index_rows(data: &[u8], bucket: usize) -> Option<Vec<(Prefix, Option<Place>)>> {
    let number = |at: usize| data.get(at..at + 4).map(|bytes| u32::from_le_bytes(bytes.try_into().unwrap()));
    if number(0)? != 16 || hash(data.get(8..24)?) != number(4)? || data[8..16] != [7, 0, bucket as u8, 0, 4, 5, 9, 30] {
        return None;
    }
    let read = |row: &[u8]| {
        let address = row[9..14].iter().fold(0u64, |n, b| n << 8 | *b as u64);
        let size = u32::from_le_bytes(row[14..18].try_into().unwrap());
        (row[..9].try_into().unwrap(), Place { segment: (address >> 30) as u16, offset: (address & (SEGMENT - 1)) as u32, size })
    };
    let end = 40 + number(32)? as usize;
    let sorted = data.get(40..end).filter(|rows| rows.len() % ROW == 0)?;
    let mut sum = (0, 0);
    let mut rows = Vec::with_capacity(sorted.len() / ROW);
    for row in sorted.chunks(ROW) {
        sum = lookup3(row, sum.0, sum.1);
        let (key, place) = read(row);
        rows.push((key, Some(place)));
    }
    if sum.0 != number(36)? {
        return None;
    }
    for page in data.get(end.next_multiple_of(0x200)..).unwrap_or_default().as_chunks::<0x200>().0 {
        for note in page.as_chunks::<24>().0 {
            let guard = u32::from_le_bytes(note[..4].try_into().unwrap());
            if guard == 0 {
                break;
            }
            if hash(&note[4..23]) | 1 << 31 == guard {
                let (key, place) = read(&note[4..]);
                rows.push((key, (note[22] == 0).then_some(place)));
            }
        }
    }
    Some(rows)
}

fn hash(data: &[u8]) -> u32 {
    lookup3(data, 0, 0).0
}

/// Bob Jenkins' `hashlittle2`.
fn lookup3(data: &[u8], first: u32, second: u32) -> (u32, u32) {
    let mut a = 0xdeadbeef_u32.wrapping_add(data.len() as u32).wrapping_add(first);
    let (mut b, mut c) = (a, a.wrapping_add(second));
    let word = |bytes: &[u8], i: usize| u32::from_le_bytes(bytes[4 * i..4 * i + 4].try_into().unwrap());
    let mut rest = data;
    while rest.len() > 12 {
        a = a.wrapping_add(word(rest, 0));
        b = b.wrapping_add(word(rest, 1));
        c = c.wrapping_add(word(rest, 2));
        a = a.wrapping_sub(c) ^ c.rotate_left(4);
        c = c.wrapping_add(b);
        b = b.wrapping_sub(a) ^ a.rotate_left(6);
        a = a.wrapping_add(c);
        c = c.wrapping_sub(b) ^ b.rotate_left(8);
        b = b.wrapping_add(a);
        a = a.wrapping_sub(c) ^ c.rotate_left(16);
        c = c.wrapping_add(b);
        b = b.wrapping_sub(a) ^ a.rotate_left(19);
        a = a.wrapping_add(c);
        c = c.wrapping_sub(b) ^ b.rotate_left(4);
        b = b.wrapping_add(a);
        rest = &rest[12..];
    }
    if rest.is_empty() {
        return (c, b);
    }
    let mut tail = [0; 12];
    tail[..rest.len()].copy_from_slice(rest);
    a = a.wrapping_add(word(&tail, 0));
    b = b.wrapping_add(word(&tail, 1));
    c = c.wrapping_add(word(&tail, 2));
    c = (c ^ b).wrapping_sub(b.rotate_left(14));
    a = (a ^ c).wrapping_sub(c.rotate_left(11));
    b = (b ^ a).wrapping_sub(a.rotate_left(25));
    c = (c ^ b).wrapping_sub(b.rotate_left(16));
    a = (a ^ c).wrapping_sub(c.rotate_left(4));
    b = (b ^ a).wrapping_sub(a.rotate_left(14));
    c = (c ^ b).wrapping_sub(b.rotate_left(24));
    (c, b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blte::tests::pack;
    use crate::testing::Folder;

    fn bytes(hex: &str) -> Vec<u8> {
        let hex: String = hex.split_whitespace().collect();
        (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect()
    }

    fn file(number: u32) -> (Key, Vec<u8>) {
        pack(&[&number.to_be_bytes(), &vec![number as u8; 100 + number as usize]])
    }

    fn open(folder: &Folder, repair: bool) -> Outcome<Store> {
        Store::open(folder.path().join("data"), folder.path().join("journal"), repair)
    }

    fn holds(store: &Store, numbers: std::ops::Range<u32>) -> bool {
        numbers.map(file).all(|(key, data)| store.read(key).is_ok_and(|found| found == data))
    }

    fn filled(folder: &Folder, numbers: std::ops::Range<u32>) -> Store {
        let mut store = open(folder, false).unwrap();
        numbers.map(file).for_each(|(key, data)| store.add(key, &data).unwrap());
        store
    }

    /// The value published with lookup3.c.
    #[test]
    fn hashes_like_the_original() {
        assert_eq!(lookup3(b"Four score and seven years ago", 0, 0), (0x17770551, 0xce7226e6));
        assert_eq!(lookup3(b"", 0, 0).0, 0xdeadbeef);
    }

    /// An entry Battle.net itself wrote, from Waypoint's tests.
    #[test]
    fn writes_headers_like_battle_net() {
        let key = bytes("000ca380442463454b 00000000000000").try_into().unwrap();
        let place = Place { segment: 0xb, offset: 0x39297ed4, size: 24394 + 30 };
        assert_eq!(header(&key, place, 0)[..], bytes("00000000000000 4b4563244480a30c00 685f0000 0000 1a5c6cfd 7944f970"));
    }

    #[test]
    fn indexes_leave_room_for_the_games_changes() {
        let row = ([0; 9], Place { segment: 0, offset: 0, size: 31 });
        for count in [0, 1, 1_819, 1_820, 3_640, 121_968] {
            let data = index_file(3, &vec![row; count]);
            let changes = (40 + count * ROW).next_multiple_of(0x1000);
            assert!(data.len() - changes >= 0x7800 && data.len().is_multiple_of(0x10000), "{count}");
            assert_eq!(index_rows(&data, 3).unwrap().len(), count);
        }
        assert_eq!(index_file(3, &vec![row; 121_968]).len(), 0x230000);
    }

    #[test]
    fn follows_the_games_changes() {
        let place = Place { segment: 2, offset: 480, size: 50 };
        let mut data = index_file(0, &[([1; 9], place), ([2; 9], place)]);
        let note = |key: u8, status: u8| {
            let mut note = [&[key; 9][..], &((2u64 << 30) + 999).to_be_bytes()[3..], &60u32.to_le_bytes(), &[status]].concat();
            note.splice(0..0, (hash(&note) | 1 << 31).to_le_bytes());
            note.push(0);
            note
        };
        let notes = [note(1, 0), note(2, 3)].concat();
        data[0x1000..0x1000 + notes.len()].copy_from_slice(&notes);
        let rows = index_rows(&data, 0).unwrap();
        assert_eq!(rows[2..], [([1; 9], Some(Place { offset: 999, size: 60, ..place })), ([2; 9], None)]);
    }

    #[test]
    fn publishes_and_adds_to_what_is_there() {
        let folder = Folder::new();
        filled(&folder, 0..40).publish().unwrap();
        let mut store = open(&folder, false).unwrap();
        assert!(holds(&store, 0..40));
        for (key, data) in (40..60).map(file) {
            store.add(key, &data).unwrap();
        }
        store.publish().unwrap();
        assert!(!folder.path().join("journal").exists());
        let store = open(&folder, false).unwrap();
        assert!(holds(&store, 0..60));
        assert_eq!(store.generations, [2; 16]);
        assert_eq!(store.index_files().unwrap().len(), 16);
        // The game looks for segment header N in bucket N.
        for bucket in 0..16 {
            let rows = index_rows(&fs::read(store.index(bucket, 2)).unwrap(), bucket).unwrap();
            let header = rows.iter().filter_map(|row| row.1).find(|place| place.size == 30).unwrap();
            assert_eq!(header.offset as usize, bucket * HEADER);
        }
    }

    #[test]
    fn a_power_cut_loses_only_what_was_not_saved() {
        let folder = Folder::new();
        let mut store = filled(&folder, 0..10);
        store.save().unwrap();
        for (key, data) in (10..15).map(file) {
            store.add(key, &data).unwrap();
        }
        drop(store);
        // And a journal row torn in half.
        OpenOptions::new().append(true).open(folder.path().join("journal")).unwrap().write_all(&[7; 11]).unwrap();
        let mut store = open(&folder, false).unwrap();
        assert!(holds(&store, 0..10) && !store.has(file(12).0));
        for (key, data) in (10..20).map(file) {
            store.add(key, &data).unwrap();
        }
        store.publish().unwrap();
        assert!(holds(&open(&folder, false).unwrap(), 0..20));
    }

    /// While an update is paused, the game can write in the same segments.
    #[test]
    fn checks_again_after_the_game_has_written() {
        let folder = Folder::new();
        filled(&folder, 0..5).publish().unwrap();
        let mut store = filled(&folder, 5..10);
        store.save().unwrap();
        let hit = store.files[&file(7).0.prefix()];
        let segment = OpenOptions::new().write(true).open(store.segment(0)).unwrap();
        segment.write_all_at(&[0xee; 40], hit.offset as u64).unwrap();
        for bucket in 0..16 {
            fs::rename(store.index(bucket, 1), store.index(bucket, 2)).unwrap();
        }
        let store = open(&folder, false).unwrap();
        assert!(holds(&store, 0..7) && !store.has(file(7).0) && holds(&store, 8..10));
    }

    #[test]
    fn repairs_lost_indexes_and_blank_segment_headers() {
        let folder = Folder::new();
        filled(&folder, 0..30).publish().unwrap();
        fs::write(folder.path().join("data/0300000001.idx"), b"broken").unwrap();
        let segment = OpenOptions::new().write(true).open(folder.path().join("data/data.000")).unwrap();
        segment.write_all_at(&[0; SEGMENT_HEADERS], 0).unwrap();
        assert!(open(&folder, false).is_err());
        let mut store = open(&folder, true).unwrap();
        store.publish().unwrap();
        let store = open(&folder, false).unwrap();
        assert!(holds(&store, 0..30));
        assert!(is_header(&store.head(0).unwrap()[..HEADER], 0, 0));
    }

    /// Pausing a repair must not bring the damaged file back.
    #[test]
    fn forgetting_survives_a_restart() {
        let folder = Folder::new();
        filled(&folder, 0..5).publish().unwrap();
        let mut store = open(&folder, false).unwrap();
        store.forget(file(3).0).unwrap();
        store.save().unwrap();
        let mut store = open(&folder, false).unwrap();
        assert!(!store.has(file(3).0) && store.has(file(2).0));
        store.add(file(3).0, &file(3).1).unwrap();
        store.publish().unwrap();
        assert!(holds(&open(&folder, false).unwrap(), 0..5));
    }
}
