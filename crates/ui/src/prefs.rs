//! The choices the interface remembers by itself. Nothing about the
//! account or the games, which belong to the engine.

use std::path::PathBuf;

use afk_api::Region;

use crate::background::Background;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Preferences {
    pub reduce_motion: bool,
    pub region: Region,
    pub background: Background,
    /// The first steps are done, or were skipped.
    pub welcomed: bool,
    /// New versions of AFK are downloaded without asking.
    pub auto_upgrade: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Preferences {
            reduce_motion: false,
            region: Region::Eu,
            background: Background::default(),
            welcomed: false,
            auto_upgrade: true,
        }
    }
}

/// The user's data folder, as the XDG convention has it.
pub fn data() -> Option<PathBuf> {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/share")))
}

fn file() -> Option<PathBuf> {
    Some(data()?.join("faro/ui.conf"))
}

impl Preferences {
    fn parse(text: &str) -> Self {
        let mut p = Preferences::default();
        for line in text.lines() {
            match line.split_once('=') {
                Some(("reduce_motion", v)) => p.reduce_motion = v == "1",
                Some(("welcomed", v)) => p.welcomed = v == "1",
                Some(("auto_upgrade", v)) => p.auto_upgrade = v == "1",
                Some(("region", "us")) => p.region = Region::Us,
                Some(("region", "kr")) => p.region = Region::Kr,
                Some(("background", v)) => {
                    p.background = Background::parse(v).unwrap_or_default();
                }
                _ => {}
            }
        }
        p
    }

    fn text(self) -> String {
        let region = match self.region {
            Region::Eu => "eu",
            Region::Us => "us",
            Region::Kr => "kr",
        };
        format!(
            "reduce_motion={}\nregion={region}\nbackground={}\nwelcomed={}\nauto_upgrade={}\n",
            u8::from(self.reduce_motion),
            self.background.name(),
            u8::from(self.welcomed),
            u8::from(self.auto_upgrade)
        )
    }

    pub fn load() -> Self {
        file()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .map_or_else(Self::default, |t| Self::parse(&t))
    }

    pub fn save(self) {
        let Some(file) = file() else { return };
        let written = file
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&file, self.text()));
        if let Err(e) = written {
            eprintln!("afk-ui: {}: {e}", file.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_saved_is_read_back() {
        let p = Preferences {
            reduce_motion: true,
            region: Region::Kr,
            background: Background::StillnessWater,
            welcomed: true,
            auto_upgrade: false,
        };
        assert_eq!(Preferences::parse(&p.text()), p);
        assert_eq!(Preferences::parse("garbage"), Preferences::default());
    }
}
