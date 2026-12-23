//! Archive indexes: where each encoded file sits inside the big archives on
//! Blizzard's servers.

use crate::key::Key;
use crate::{Outcome, fail};

const FOOTER: usize = 28;

pub struct Entry {
    pub key: Key,
    pub size: u64,
    pub offset: u64,
}

/// Checks an index against its name, then lists its entries. The name covers
/// the footer, the footer the table of contents, and that every page.
pub fn read(data: &[u8], name: Key) -> Outcome<Vec<Entry>> {
    let damaged = || fail(format!("Índice {name} dañado"));
    let Some(body) = data.len().checked_sub(FOOTER) else { return damaged() };
    let footer = &data[body..];
    if Key::of(footer) != name || footer[8] != 1 || footer[13..16] != [4, 16, 8] || footer[11] == 0 {
        return damaged();
    }
    let page = footer[11] as usize * 1024;
    let row = 20 + footer[12] as usize;
    let per_page = page / row;
    let count = u32::from_le_bytes(footer[16..20].try_into().unwrap()) as usize;
    let pages = count.div_ceil(per_page);
    if body != pages * (page + 24) {
        return damaged();
    }
    let (content, table) = data[..body].split_at(pages * page);
    if Key::of(table).0[..8] != footer[..8] {
        return damaged();
    }
    let sums = &table[pages * 16..];
    let mut entries = Vec::with_capacity(count);
    for (page, sum) in content.chunks(page).zip(sums.chunks(8)) {
        if Key::of(page).0[..8] != *sum {
            return damaged();
        }
        for row in page.chunks_exact(row).take(per_page.min(count - entries.len())) {
            let number = |bytes: &[u8]| bytes.iter().fold(0, |n, b| n << 8 | *b as u64);
            entries.push(Entry { key: Key::read(row), size: number(&row[16..20]), offset: number(&row[20..]) });
        }
    }
    Ok(entries)
}

#[cfg(any(test, feature = "testing"))]
#[cfg_attr(not(test), allow(unused_imports, dead_code))]
pub mod tests {
    use super::*;

    pub fn build(files: &[(Key, u32, u32)]) -> (Key, Vec<u8>) {
        let mut files = files.to_vec();
        files.sort();
        let (mut out, mut last, mut sums) = (Vec::new(), Vec::new(), Vec::new());
        for page in files.chunks(4096 / 24) {
            let mut bytes = Vec::new();
            for (key, size, offset) in page {
                bytes.extend(key.0);
                bytes.extend(size.to_be_bytes());
                bytes.extend(offset.to_be_bytes());
            }
            bytes.resize(4096, 0);
            last.extend(page.last().unwrap().0.0);
            sums.extend(&Key::of(&bytes).0[..8]);
            out.extend(bytes);
        }
        let table = [last, sums].concat();
        let mut footer = Key::of(&table).0[..8].to_vec();
        footer.extend([1, 0, 0, 4, 4, 4, 16, 8]);
        footer.extend((files.len() as u32).to_le_bytes());
        let sum = Key::of(&[&footer[8..], &[0; 8]].concat());
        footer.extend(&sum.0[..8]);
        (Key::of(&footer), [out, table, footer].concat())
    }

    #[test]
    fn reads_every_page_and_notices_damage() {
        let files: Vec<_> = (0..400u32).map(|i| (Key::of(&i.to_be_bytes()), i + 1, i * 10)).collect();
        let (name, data) = build(&files);
        let found = read(&data, name).unwrap();
        assert_eq!(found.len(), 400);
        assert!(found.iter().all(|e| files.contains(&(e.key, e.size as u32, e.offset as u32))));
        for at in [0, 4096, 3 * 4096, data.len() - 1] {
            let mut bad = data.clone();
            bad[at] ^= 1;
            assert!(read(&bad, name).is_err(), "byte {at}");
        }
    }
}
