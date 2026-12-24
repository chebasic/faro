//! What can be behind everything: the pictures of the "After Hours" pack, the
//! rings drawn in code or the game's own image.

/// A file of the pack, built into the program.
macro_rules! pack {
    ($shape:literal, $name:literal) => {
        include_bytes!(concat!(
            "../../../brand/backgrounds/",
            $shape,
            "/",
            $name,
            ".webp"
        ))
        .as_slice()
    };
}

macro_rules! pictures {
    ($($name:ident, $title:literal, $file:literal;)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Background {
            $($name,)*
            /// The rings of AFK's door, in each game's colour.
            Rings,
            /// The game's own image, or the first picture when it has none.
            Game,
        }

        impl Background {
            pub const ALL: &'static [Self] = &[$(Self::$name,)* Self::Rings, Self::Game];

            /// The name kept in the preferences and taken by `--background`.
            pub fn name(self) -> &'static str {
                match self {
                    $(Self::$name => $file,)*
                    Self::Rings => "rings",
                    Self::Game => "game",
                }
            }

            /// The name shown in the settings.
            pub fn title(self) -> &'static str {
                match self {
                    $(Self::$name => $title,)*
                    Self::Rings => "Abstracto",
                    Self::Game => "Del juego",
                }
            }

            /// The picture as a WebP file, cut for a 16:9 screen or for the
            /// Deck's 16:10. `None` for those that are not pictures.
            pub fn picture(self, wide: bool) -> Option<&'static [u8]> {
                match self {
                    $(Self::$name if wide => Some(pack!("16x9", $file)),
                    Self::$name => Some(pack!("16x10", $file)),)*
                    Self::Rings | Self::Game => None,
                }
            }
        }
    };
}

pictures! {
    Ember, "Ember", "ember";
    EmberGold, "Ember Gold", "ember-gold";
    ObsidianRibbons, "Obsidian Ribbons", "obsidian-ribbons";
    ObsidianRibs, "Obsidian Ribs", "obsidian-ribs";
    ShelterShadow, "Shelter Shadow", "shelter-shadow";
    ShelterColumns, "Shelter Columns", "shelter-columns";
    StillnessDunes, "Stillness Dunes", "stillness-dunes";
    StillnessWater, "Stillness Water", "stillness-water";
}

/// The games bring their own pictures; the pack stands in for the rest.
impl Default for Background {
    fn default() -> Self {
        Background::Game
    }
}

impl Background {
    /// The picture to draw when this choice has none to offer for a game.
    pub fn fallback(self) -> Self {
        match self {
            Background::Game => Background::Ember,
            other => other,
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|b| b.name() == name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_picture_opens_at_both_shapes() {
        for background in Background::ALL {
            assert_eq!(Background::parse(background.name()), Some(*background));
            for (wide, size) in [(false, (1280, 800)), (true, (1920, 1080))] {
                if let Some(file) = background.picture(wide) {
                    let image = image::load_from_memory(file).expect("a picture");
                    assert_eq!((image.width(), image.height()), size);
                }
            }
        }
    }
}
