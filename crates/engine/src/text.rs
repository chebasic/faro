//! Blizzard's two text formats: tables of columns split by `|`, and
//! `name = values` configurations.

use crate::key::Key;
use crate::{Outcome, fail};
use std::collections::BTreeMap;

pub type Row = BTreeMap<String, String>;

pub fn table(data: &[u8]) -> Outcome<Vec<Row>> {
    let Ok(text) = std::str::from_utf8(data) else { return fail("Tabla de versiones ilegible") };
    let mut lines = text.lines().filter(|line| !line.trim().is_empty() && !line.starts_with('#'));
    let names: Vec<&str> = lines.next().unwrap_or_default().split('|').map(|n| n.split('!').next().unwrap()).collect();
    lines
        .map(|line| {
            let values: Vec<&str> = line.split('|').collect();
            if values.len() != names.len() {
                return fail("Tabla de versiones con columnas de más o de menos");
            }
            // Carriage returns would let a value break out of `.build.info`.
            Ok(names.iter().zip(values).map(|(n, v)| (n.to_string(), v.trim().to_string())).collect())
        })
        .collect()
}

pub struct Config(BTreeMap<String, Vec<String>>);

impl Config {
    pub fn parse(data: &[u8]) -> Outcome<Self> {
        let Ok(text) = std::str::from_utf8(data) else { return fail("Configuración ilegible") };
        let pairs = text.lines().filter(|line| !line.starts_with('#')).filter_map(|line| line.split_once('='));
        Ok(Self(pairs.map(|(n, v)| (n.trim().into(), v.split_whitespace().map(str::to_owned).collect())).collect()))
    }

    pub fn list(&self, name: &str) -> &[String] {
        self.0.get(name).map_or(&[], Vec::as_slice)
    }

    pub fn key(&self, name: &str, position: usize) -> Outcome<Key> {
        match self.list(name).get(position) {
            Some(text) => Key::parse(text),
            None => fail(format!("Falta «{name}» en la configuración de Blizzard")),
        }
    }

    pub fn number(&self, name: &str, position: usize) -> Option<u64> {
        self.list(name).get(position)?.parse().ok()
    }

    /// Every file the build names with a content key and an encoded key:
    /// name, encoded key and encoded size.
    pub fn files(&self) -> impl Iterator<Item = (&str, Key, u64)> {
        self.0.iter().filter_map(|(name, values)| {
            let [content, encoded] = values.as_slice() else { return None };
            Key::parse(content).ok()?;
            Some((name.as_str(), Key::parse(encoded).ok()?, self.number(&format!("{name}-size"), 1)?))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_tables_and_configurations() {
        let rows = table(b"Region!STRING:0|Build!HEX:16\n## seqn = 1\nus|a\neu|b\n").unwrap();
        assert_eq!(rows[1]["Build"], "b");
        assert!(table(b"A|B\n1\n").is_err());

        let (c, e) = ("0".repeat(32), "1".repeat(32));
        let config = Config::parse(format!("# x\n\nroot = {c}\nvfs-1 = {c} {e}\nvfs-1-size = 9 5\n").as_bytes()).unwrap();
        assert_eq!(config.files().collect::<Vec<_>>(), [("vfs-1", Key([0x11; 16]), 5)]);
        assert!(config.key("missing", 0).is_err());
    }
}
