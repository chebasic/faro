//! BLTE, the container of every file on Blizzard's servers: a header with
//! the MD5 of each chunk, then the chunks, plain or compressed.

use crate::key::Key;
use crate::{Outcome, fail};
use flate2::read::ZlibDecoder;
use std::io::Read;

struct Chunk<'a> {
    data: &'a [u8],
    /// Decoded size, when there is a chunk table.
    size: Option<usize>,
}

/// Checks a file exactly as the server sent it. Its key is the MD5 of the
/// header, whose table then covers every other byte.
pub fn verify(data: &[u8], key: Key) -> Outcome {
    chunks(data, Some(key)).map(drop)
}

pub fn decode(data: &[u8], key: Key) -> Outcome<Vec<u8>> {
    let mut out = Vec::new();
    for chunk in chunks(data, Some(key))? {
        unpack(&chunk, &mut out)?;
    }
    Ok(out)
}

fn unpack(chunk: &Chunk, out: &mut Vec<u8>) -> Outcome {
    let start = out.len();
    let Some((mode, body)) = chunk.data.split_first() else { return fail("Archivo con un bloque vacío") };
    match mode {
        b'N' => out.extend_from_slice(body),
        b'Z' => {
            out.reserve(chunk.size.unwrap_or(0));
            // One byte over the promised size is enough to notice a lie.
            let limit = chunk.size.map_or(u64::MAX, |size| size as u64 + 1);
            if ZlibDecoder::new(body).take(limit).read_to_end(out).is_err() {
                return fail("Archivo comprimido dañado");
            }
        }
        b'F' => {
            for inner in chunks(body, None)? {
                unpack(&inner, out)?;
            }
        }
        mode => return fail(format!("Archivo con un formato no admitido ({})", *mode as char)),
    }
    if chunk.size.is_some_and(|size| out.len() - start != size) {
        return fail("Archivo con un tamaño inesperado");
    }
    Ok(())
}

fn chunks(data: &[u8], key: Option<Key>) -> Outcome<Vec<Chunk<'_>>> {
    let damaged = || fail("Archivo dañado");
    if data.len() < 9 || &data[..4] != b"BLTE" {
        return damaged();
    }
    let header = u32::from_be_bytes(data[4..8].try_into().unwrap()) as usize;
    if header > data.len() || key.is_some_and(|key| Key::of(if header == 0 { data } else { &data[..header] }) != key) {
        return damaged();
    }
    if header == 0 {
        return Ok(vec![Chunk { data: &data[8..], size: None }]);
    }
    if header < 36 || data[8] != 0x0f || !(header - 12).is_multiple_of(24) {
        return damaged();
    }
    let mut rest = &data[header..];
    let mut found = Vec::with_capacity((header - 12) / 24);
    for row in data[12..header].chunks(24) {
        let number = |at: usize| u32::from_be_bytes(row[at..at + 4].try_into().unwrap()) as usize;
        let Some((chunk, after)) = rest.split_at_checked(number(0)) else { return damaged() };
        if Key::of(chunk) != Key::read(&row[8..]) {
            return damaged();
        }
        found.push(Chunk { data: chunk, size: Some(number(4)) });
        rest = after;
    }
    if rest.is_empty() { Ok(found) } else { damaged() }
}

#[cfg(any(test, feature = "testing"))]
#[cfg_attr(not(test), allow(unused_imports, dead_code))]
pub mod tests {
    use super::*;
    use flate2::{Compression, write::ZlibEncoder};
    use std::io::Write;

    /// Packs chunks of content, compressing every other one.
    pub fn pack(parts: &[&[u8]]) -> (Key, Vec<u8>) {
        let mut header = b"BLTE".to_vec();
        header.extend((12 + 24 * parts.len() as u32).to_be_bytes());
        header.extend((0x0f00_0000 | parts.len() as u32).to_be_bytes());
        let mut body = Vec::new();
        for (i, part) in parts.iter().enumerate() {
            let chunk = if i % 2 == 0 {
                [b"N", *part].concat()
            } else {
                let mut zlib = ZlibEncoder::new(b"Z".to_vec(), Compression::fast());
                zlib.write_all(part).unwrap();
                zlib.finish().unwrap()
            };
            header.extend((chunk.len() as u32).to_be_bytes());
            header.extend((part.len() as u32).to_be_bytes());
            header.extend(Key::of(&chunk).0);
            body.extend(chunk);
        }
        (Key::of(&header), [header, body].concat())
    }

    #[test]
    fn decodes_and_notices_any_change() {
        let (key, data) = pack(&[b"hello ", b"wooooooooorld"]);
        assert_eq!(decode(&data, key).unwrap(), b"hello wooooooooorld");
        for at in 0..data.len() {
            let mut bad = data.clone();
            bad[at] ^= 1;
            assert!(verify(&bad, key).is_err(), "byte {at}");
        }
        assert!(verify(&data[..data.len() - 1], key).is_err());
        assert!(verify(&[&data[..], b"x"].concat(), key).is_err());
    }

    #[test]
    fn decodes_a_file_without_a_table() {
        let data = b"BLTE\0\0\0\0Nplain";
        assert_eq!(decode(data, Key::of(data)).unwrap(), b"plain");
        assert!(decode(data, Key([0; 16])).is_err());
    }
}
