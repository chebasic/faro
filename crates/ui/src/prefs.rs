//! The two choices the interface remembers by itself. Nothing about the
//! account or the games, which belong to the engine.

use std::path::PathBuf;

use faro_api::Region;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Preferences {
    pub reduce_motion: bool,
    pub region: Region,
}

impl Default for Preferences {
    fn default() -> Self {
        Preferences {
            reduce_motion: false,
            region: Region::Eu,
        }
    }
}

fn file() -> Option<PathBuf> {
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/share")))?;
    Some(data.join("faro/ui.conf"))
}

impl Preferences {
    fn parse(text: &str) -> Self {
        let mut p = Preferences::default();
        for line in text.lines() {
            match line.split_once('=') {
                Some(("reduce_motion", v)) => p.reduce_motion = v == "1",
                Some(("region", "us")) => p.region = Region::Us,
                Some(("region", "kr")) => p.region = Region::Kr,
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
            "reduce_motion={}\nregion={region}\n",
            u8::from(self.reduce_motion)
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
            eprintln!("faro-ui: {}: {e}", file.display());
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
        };
        assert_eq!(Preferences::parse(&p.text()), p);
        assert_eq!(Preferences::parse("garbage"), Preferences::default());
    }
}
