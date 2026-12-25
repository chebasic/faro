//! Opens and draws pictures in other threads, so that the interface never waits
//! for one: it asks for what it wants to show, and shows it once it is there.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};

use image::{imageops, RgbaImage};
use slint::{Image, Rgba8Pixel, SharedPixelBuffer};

use crate::art;
use crate::background::Background;

const WORKERS: usize = 3;
/// The games' own backgrounds that are kept: each is several megabytes.
const HEROES: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Source {
    /// A card or a logo.
    File(PathBuf),
    /// A game's own background.
    Hero(PathBuf),
    /// A background of the pack, for a wide screen or for the Deck's.
    Pack(Background, bool),
    /// The same, for a card.
    PackCard(Background),
    /// The rings in a game's colour, as background and for a card.
    Rings(String),
    RingsCard(String),
}

/// A picture and, for backgrounds, its soft copy for the glass.
#[derive(Clone, Default)]
pub struct Picture {
    pub image: Image,
    pub frost: Image,
}

pub enum Load {
    Waiting,
    Ready(Picture),
    /// It cannot be opened.
    Failed,
}

type Pixels = SharedPixelBuffer<Rgba8Pixel>;
type Drawn = Option<(Pixels, Option<Pixels>)>;

pub struct Pictures {
    known: HashMap<Source, Option<Picture>>,
    /// Asked for and not yet here.
    waiting: Vec<Source>,
    /// Oldest first.
    heroes: Vec<Source>,
    jobs: Sender<Source>,
    drawn: Receiver<(Source, Drawn)>,
}

impl Pictures {
    pub fn new() -> Self {
        let (jobs, queue) = channel::<Source>();
        let (sender, drawn) = channel();
        let queue = Arc::new(Mutex::new(queue));
        for _ in 0..WORKERS {
            let (queue, sender) = (queue.clone(), sender.clone());
            std::thread::spawn(move || loop {
                let next = queue.lock().unwrap().recv();
                let Ok(source) = next else { break };
                let picture = draw(&source);
                if sender.send((source, picture)).is_err() {
                    break;
                }
            });
        }
        Pictures {
            known: HashMap::new(),
            waiting: Vec::new(),
            heroes: Vec::new(),
            jobs,
            drawn,
        }
    }

    /// The picture if it is here. Otherwise it is asked for.
    pub fn get(&mut self, source: &Source) -> Load {
        match self.known.get(source) {
            Some(Some(picture)) => return Load::Ready(picture.clone()),
            Some(None) => return Load::Failed,
            None => {}
        }
        if !self.waiting.contains(source) {
            self.waiting.push(source.clone());
            let _ = self.jobs.send(source.clone());
        }
        Load::Waiting
    }

    /// Takes in what is ready. Returns whether there was anything.
    pub fn collect(&mut self) -> bool {
        let mut any = false;
        while let Ok((source, drawn)) = self.drawn.try_recv() {
            self.keep(source, drawn);
            any = true;
        }
        any
    }

    /// Nothing asked for is still to come.
    pub fn settled(&self) -> bool {
        self.waiting.is_empty()
    }

    /// Waits for everything asked for.
    pub fn finish(&mut self) {
        while !self.settled() {
            match self.drawn.recv() {
                Ok((source, drawn)) => self.keep(source, drawn),
                Err(_) => break,
            }
        }
    }

    fn keep(&mut self, source: Source, drawn: Drawn) {
        self.waiting.retain(|s| *s != source);
        if matches!(source, Source::Hero(_)) {
            if self.heroes.len() == HEROES {
                self.known.remove(&self.heroes.remove(0));
            }
            self.heroes.push(source.clone());
        }
        let picture = drawn.map(|(image, frost)| Picture {
            image: Image::from_rgba8(image),
            frost: frost.map(Image::from_rgba8).unwrap_or_default(),
        });
        self.known.insert(source, picture);
    }
}

fn pixels(image: &RgbaImage) -> Pixels {
    SharedPixelBuffer::clone_from_slice(image.as_raw(), image.width(), image.height())
}

fn draw(source: &Source) -> Drawn {
    let opened = match source {
        Source::File(path) | Source::Hero(path) => image::open(path)
            .map(|i| i.to_rgba8())
            .map_err(|e| format!("{}: {e}", path.display())),
        Source::Pack(background, wide) => pack(*background, *wide),
        Source::PackCard(background) => pack(*background, false)
            .map(|i| imageops::resize(&centre(&i), 360, 480, imageops::FilterType::Triangle)),
        Source::Rings(id) => Ok(art::backdrop(id, 1280, 800)),
        Source::RingsCard(id) => Ok(art::backdrop(id, 360, 480)),
    };
    let image = match opened {
        Ok(image) => image,
        Err(error) => {
            eprintln!("afk-ui: {error}");
            return None;
        }
    };
    let backdrop = matches!(
        source,
        Source::Hero(_) | Source::Pack(..) | Source::Rings(_)
    );
    let frost = backdrop.then(|| pixels(&art::frosted(&image)));
    Some((pixels(&image), frost))
}

fn pack(background: Background, wide: bool) -> Result<RgbaImage, String> {
    let file = background
        .picture(wide)
        .ok_or_else(|| format!("{} no es una imagen", background.name()))?;
    image::load_from_memory(file)
        .map(|i| i.to_rgba8())
        .map_err(|e| format!("{}: {e}", background.name()))
}

/// The middle of a wide picture, in the shape of a card.
fn centre(image: &RgbaImage) -> RgbaImage {
    let width = (image.height() * 3 / 4).min(image.width());
    let x = (image.width() - width) / 2;
    imageops::crop_imm(image, x, 0, width, image.height()).to_image()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_arrive_and_a_bad_one_fails() {
        let mut pictures = Pictures::new();
        let good = Source::PackCard(Background::Ember);
        let bad = Source::File("/nowhere.png".into());
        assert!(matches!(pictures.get(&good), Load::Waiting));
        assert!(matches!(pictures.get(&bad), Load::Waiting));
        assert!(!pictures.settled());
        pictures.finish();
        let Load::Ready(picture) = pictures.get(&good) else {
            panic!("no picture")
        };
        assert_eq!(
            (picture.image.size().width, picture.image.size().height),
            (360, 480)
        );
        assert!(matches!(pictures.get(&bad), Load::Failed));
    }
}
