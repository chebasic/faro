//! The pictures of Blizzard's games, from the public catalogue its own launcher
//! reads. They go to the user's computer and are never part of AFK.

use crate::key::Key;
use crate::net::Server;
use crate::{Outcome, Pause, fail, write_file};
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::path::Path;

/// Where a wanted game is in the catalogue.
pub struct Wanted {
    /// Folder its pictures are left in.
    pub folder: &'static str,
    pub product: &'static str,
    /// Which version of the product, when it has several.
    pub version: Option<&'static str>,
}

/// Catalogue field and the name its picture is saved under.
const PICTURES: [(&str, &str); 3] = [("key_art", "cover"), ("logo", "logo"), ("background", "hero")];

/// Leaves `cover`, `logo` and `hero` of each game found in `to/<folder>`.
/// Returns how many games have at least a cover.
pub fn fetch(server: &Server, region: &str, wanted: &[Wanted], to: &Path) -> Outcome<usize> {
    let (build, files) = server.catalog(region, &Pause::default())?;
    let config = crate::text::Config::parse(&files.config(build)?)?;
    let root = json(&files.plain(config.key("root", 0)?)?)?;

    let mut products = HashMap::new();
    let mut pictures = HashMap::new();
    hashes(&root, &mut pictures);
    for fragment in root["fragments"].as_array().into_iter().flatten() {
        // The others are exceptions for some accounts, or are encrypted.
        if !fragment["requires"].is_null() || !fragment["decryption_key_id"].is_null() {
            continue;
        }
        let Some(hash) = fragment["hash"].as_str() else { continue };
        let mut fragment = json(&files.plain(Key::parse(hash)?)?)?;
        hashes(&fragment, &mut pictures);
        if let Value::Array(list) = fragment["products"].take() {
            for mut product in list {
                if let Some(id) = product["id"].as_str().map(str::to_owned) {
                    products.insert(id, product["base"].take());
                }
            }
        }
    }

    let mut found = 0;
    for game in wanted {
        let Some(base) = products.get(game.product) else { continue };
        let version = game.version.map_or(&Value::Null, |name| &base["types"][name]);
        // A version may show as another product, as WoW's Classic ones do.
        let shown = version["override_product_id"].as_str().and_then(|id| products.get(id));
        let folder = to.join(game.folder);
        for (field, name) in PICTURES {
            let picture = [Some(version), shown, Some(base)]
                .into_iter()
                .flatten()
                .find_map(|level| level[field].as_str())
                .and_then(|id| pictures.get(id));
            let Some((hash, extension)) = picture else { continue };
            fs::create_dir_all(&folder)?;
            write_file(&folder.join(format!("{name}.{extension}")), &files.plain(Key::parse(hash)?)?)?;
            found += usize::from(name == "cover");
        }
    }
    match found {
        0 => fail("El catálogo de Blizzard no trae ninguno de los juegos"),
        _ => Ok(found),
    }
}

fn json(data: &[u8]) -> Outcome<Value> {
    serde_json::from_slice(data).or_else(|error| fail(format!("El catálogo de Blizzard no se entiende: {error}")))
}

/// Picture id to its content hash and extension.
fn hashes(document: &Value, into: &mut HashMap<String, (String, String)>) {
    for (id, file) in document["files"]["default"].as_object().into_iter().flatten() {
        let extension = file["name"].as_str().and_then(|name| name.rsplit_once('.'));
        if let (Some(hash), Some((_, extension))) = (file["hash"].as_str(), extension) {
            let extension = extension.to_ascii_lowercase();
            // Only the kinds AFK draws; the name goes into a path.
            if ["jpg", "png", "webp"].contains(&extension.as_str()) {
                into.insert(id.clone(), (hash.into(), extension));
            }
        }
    }
}
