//! The pictures of Blizzard's games, from the public catalogue its own launcher
//! reads. They go to the user's computer and are never part of AFK.

use crate::key::Key;
use crate::net::{Server, parallel};
use crate::{Error, Outcome, Pause, fail};
use serde_json::Value;
use std::collections::HashMap;

/// Where a wanted game is in the catalogue.
pub struct Wanted {
    /// The caller's name for it.
    pub folder: &'static str,
    pub product: &'static str,
    /// Which version of the product, when it has several.
    pub version: Option<&'static str>,
}

/// One picture, as Blizzard has it.
pub struct Picture {
    pub folder: &'static str,
    /// `cover`, `logo` or `hero`.
    pub name: &'static str,
    pub data: Vec<u8>,
}

/// Catalogue field and the name its picture goes by.
const PICTURES: [(&str, &str); 3] = [("key_art", "cover"), ("logo", "logo"), ("background", "hero")];

/// Gets the pictures of the wanted games, several at a time.
///
/// `urgency` is asked about each picture: `None` leaves it out, and the lowest
/// numbers come first. `keep` gets each one as it arrives, in any thread.
/// `left` is told how many of the most urgent, those with 0, are still to come.
///
/// One picture that fails does not stop the rest. Returns whether all arrived.
pub fn fetch(
    server: &Server,
    region: &str,
    wanted: &[Wanted],
    urgency: impl Fn(&str, &str) -> Option<u8>,
    keep: impl Fn(Picture) -> Result<(), String> + Send + Sync + 'static,
    mut left: impl FnMut(usize),
) -> Outcome<bool> {
    let pause = Pause::default();
    let (build, files) = server.catalog(region, &pause)?;
    let config = crate::text::Config::parse(&files.config(build)?)?;
    let root = json(&files.plain(config.key("root", 0)?)?)?;

    let mut parts = Vec::new();
    for fragment in root["fragments"].as_array().into_iter().flatten() {
        // The others are exceptions for some accounts, or are encrypted.
        if !fragment["requires"].is_null() || !fragment["decryption_key_id"].is_null() {
            continue;
        }
        if let Some(hash) = fragment["hash"].as_str() {
            parts.push((parts.len(), Key::parse(hash)?));
        }
    }
    let source = files.clone();
    let get = move |(order, key): (usize, Key)| Ok((order, json(&source.plain(key)?)?));
    let mut fragments = Vec::new();
    let each = |fragment| {
        fragments.push(fragment);
        Ok(())
    };
    parallel(parts, get, &pause, each, || ())?;
    // Where two disagree, the last one counts.
    fragments.sort_by_key(|(order, _)| *order);

    let mut products = HashMap::new();
    let mut pictures = HashMap::new();
    hashes(&root, &mut pictures);
    for (_, mut fragment) in fragments {
        hashes(&fragment, &mut pictures);
        if let Value::Array(list) = fragment["products"].take() {
            for mut product in list {
                if let Some(id) = product["id"].as_str().map(str::to_owned) {
                    products.insert(id, product["base"].take());
                }
            }
        }
    }

    let (mut jobs, mut known) = (Vec::new(), false);
    for game in wanted {
        let Some(base) = products.get(game.product) else { continue };
        let version = game.version.map_or(&Value::Null, |name| &base["types"][name]);
        // A version may show as another product, as WoW's Classic ones do.
        let shown = version["override_product_id"].as_str().and_then(|id| products.get(id));
        for (field, name) in PICTURES {
            let picture = [Some(version), shown, Some(base)]
                .into_iter()
                .flatten()
                .find_map(|level| level[field].as_str())
                .and_then(|id| pictures.get(id));
            let Some(hash) = picture else { continue };
            known = true;
            if let Some(urgency) = urgency(game.folder, name) {
                jobs.push((urgency, game.folder, name, Key::parse(hash)?));
            }
        }
    }
    if !known {
        return fail("El catálogo de Blizzard no trae ninguno de los juegos");
    }
    jobs.sort_by_key(|job| job.0);
    let mut urgent = jobs.iter().filter(|job| job.0 == 0).count();
    left(urgent);

    let mut whole = true;
    let get = move |(urgency, folder, name, key): (u8, &'static str, &'static str, Key)| {
        let result = match files.plain(key) {
            Ok(data) => keep(Picture { folder, name, data }),
            Err(Error::Failed(message)) => Err(message),
            Err(Error::Paused) => Err("descarga interrumpida".into()),
        };
        Ok((urgency, result.map_err(|error| format!("{folder}, {name}: {error}"))))
    };
    let each = |(urgency, result): (u8, Result<(), String>)| {
        if let Err(error) = result {
            eprintln!("afk: {error}");
            whole = false;
        }
        if urgency == 0 {
            urgent -= 1;
            left(urgent);
        }
        Ok(())
    };
    parallel(jobs, get, &pause, each, || ())?;
    Ok(whole)
}

fn json(data: &[u8]) -> Outcome<Value> {
    serde_json::from_slice(data).or_else(|error| fail(format!("El catálogo de Blizzard no se entiende: {error}")))
}

/// Picture id to its content hash.
fn hashes(document: &Value, into: &mut HashMap<String, String>) {
    for (id, file) in document["files"]["default"].as_object().into_iter().flatten() {
        let extension = file["name"].as_str().and_then(|name| name.rsplit_once('.'));
        if let (Some(hash), Some((_, extension))) = (file["hash"].as_str(), extension) {
            // Only the kinds AFK draws.
            if ["jpg", "png", "webp"].contains(&extension.to_ascii_lowercase().as_str()) {
                into.insert(id.clone(), hash.into());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Site;
    use std::sync::{Arc, Mutex};

    const WANTED: [Wanted; 2] = [
        Wanted { folder: "one", product: "A", version: None },
        Wanted { folder: "two", product: "B", version: Some("old") },
    ];

    #[test]
    fn urgent_pictures_come_first_and_a_lost_one_is_told() {
        let site = Site::new();
        site.publish_catalog();
        let kept = Arc::new(Mutex::new(Vec::new()));
        let run = |urgency: fn(&str, &str) -> Option<u8>| {
            let (into, mut left) = (kept.clone(), Vec::new());
            let keep = move |picture: Picture| {
                into.lock().unwrap().push((picture.folder, picture.name, picture.data));
                Ok(())
            };
            let whole = fetch(&site.server(), "eu", &WANTED, urgency, keep, |count| left.push(count)).unwrap();
            (whole, left, std::mem::take(&mut *kept.lock().unwrap()))
        };

        let (whole, left, mut arrived) = run(|_, name| (name != "hero").then_some(u8::from(name != "cover")));
        arrived.sort();
        assert!(whole);
        assert_eq!(left, [2, 1, 0]);
        let expected = [("one", "cover", b"cover a".to_vec()), ("one", "logo", b"logo a".to_vec()), ("two", "cover", b"cover b".to_vec())];
        assert_eq!(arrived, expected);

        // The catalogue names a hero that the server does not have.
        let (whole, left, arrived) = run(|_, name| (name != "logo").then_some(0));
        assert!(!whole);
        assert_eq!((left.last(), arrived.len()), (Some(&0), 2));
    }
}
