//! Assets reachable from the jukebox song definitions in loaded native mods.

use super::{
    AssetRoot, BTreeMap, BTreeSet, HashMap, HashSet, MAX_ASSET, Pack, Value, io,
    read_shipped_asset, read_shipped_file, shipped_asset, sound_id, sound_references,
};

impl Pack {
    pub(super) fn local_sound_assets(&mut self, namespace: &str) -> io::Result<()> {
        let path = format!("assets/{namespace}/moddedmc/local_sounds.json");
        let Some(bytes) = shipped_asset(&path).and_then(|file| read_shipped_asset(&file)) else {
            return Ok(());
        };
        let Ok(names) = serde_json::from_slice::<Vec<String>>(&bytes) else {
            tracing::warn!("moddedmc: invalid local sound catalog {path}");
            return Ok(());
        };
        self.referenced_sounds(
            names
                .into_iter()
                .map(|name| format!("{namespace}:{name}"))
                .collect(),
        )
    }

    pub(super) fn jukebox_assets(&mut self, roots: &[AssetRoot]) -> io::Result<()> {
        let songs = mod_songs(roots);
        let mut sounds = Vec::new();
        let mut descriptions = BTreeMap::<_, HashSet<_>>::new();
        for ((namespace, _), song) in &songs {
            let sound = &song["sound_event"];
            if let Some(id) = sound.as_str().or_else(|| sound["sound_id"].as_str()) {
                sounds.push(id.to_owned());
            }
            translation_keys(
                &song["description"],
                descriptions.entry(namespace).or_default(),
            );
        }
        self.referenced_sounds(sounds)?;
        for (namespace, keys) in descriptions {
            self.translations(namespace, &keys, true);
        }
        Ok(())
    }

    fn referenced_sounds(&mut self, mut sounds: Vec<String>) -> io::Result<()> {
        use serde_json::Map;

        let mut definitions = HashMap::<_, Map<String, Value>>::new();
        let mut selected = BTreeMap::<_, Map<String, Value>>::new();
        while let Some(id) = sounds.pop() {
            let Some((namespace, name)) = sound_id(&id) else {
                continue;
            };
            let path = format!("assets/{namespace}/sounds.json");
            let entries = definitions.entry(namespace.to_owned()).or_insert_with(|| {
                // The client already has vanilla events. Read shipped overrides, if any.
                let mut entries: Map<String, Value> = if namespace == "minecraft" {
                    Map::new()
                } else {
                    self.read_jar_asset(namespace, &path)
                        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                        .unwrap_or_default()
                };
                if let Some(shipped) = shipped_asset(&path)
                    .and_then(|file| read_shipped_asset(&file))
                    .and_then(|bytes| serde_json::from_slice::<Map<String, Value>>(&bytes).ok())
                {
                    entries.extend(shipped);
                }
                entries
            });
            // Consume each definition once, including when sound events refer to each other.
            let Some(event) = entries.remove(name) else {
                continue;
            };
            for (reference, is_event) in sound_references(&event) {
                if is_event {
                    sounds.push(reference.to_owned());
                } else {
                    self.sound_file(reference, true);
                }
            }
            selected
                .entry(namespace.to_owned())
                .or_insert_with(|| {
                    self.files
                        .get(&path)
                        .and_then(|bytes| serde_json::from_slice(bytes).ok())
                        .unwrap_or_default()
                })
                .insert(name.to_owned(), event);
        }
        for (namespace, entries) in selected {
            let subtitles = entries
                .values()
                .filter_map(|event| event.get("subtitle").and_then(Value::as_str))
                .collect();
            self.translations(&namespace, &subtitles, true);
            self.json(
                &format!("assets/{namespace}/sounds.json"),
                &Value::Object(entries),
            )?;
        }
        Ok(())
    }
}

fn mod_songs(roots: &[AssetRoot]) -> BTreeMap<(String, String), Value> {
    let mut songs = BTreeMap::new();
    // Match Pumpkin's directory aliases and last-pack-wins order.
    for root in roots {
        for directory in ["jukebox_song", "jukebox_songs"] {
            let mut ids = BTreeSet::new();
            match root {
                AssetRoot::Dir(dir) => crate::resources::list_in_root(dir, directory, &mut ids),
                AssetRoot::Mmc(archive) => {
                    crate::resources::list_in_paths(archive.data_paths(), directory, &mut ids);
                }
            }
            for id in ids {
                let Some((namespace, path)) = id.split_once(':') else {
                    continue;
                };
                let Some(name) = path
                    .strip_prefix(directory)
                    .and_then(|p| p.strip_suffix(".json"))
                else {
                    continue;
                };
                let bytes = match root {
                    AssetRoot::Dir(dir) => {
                        let file = dir.join("data").join(namespace).join(path);
                        read_shipped_file(&file)
                    }
                    AssetRoot::Mmc(archive) => {
                        let rel = format!("data/{namespace}/{path}");
                        archive.read_entry_capped(&rel, MAX_ASSET)
                    }
                };
                if let Some(song) = bytes.and_then(|bytes| serde_json::from_slice(&bytes).ok()) {
                    songs.insert((namespace.to_owned(), name.to_owned()), song);
                }
            }
        }
    }
    songs
}

pub(super) fn translation_keys<'a>(text: &'a Value, keys: &mut HashSet<&'a str>) {
    if let Some(key) = text["translate"].as_str() {
        keys.insert(key);
    }
    if let Some(children) = text.as_array() {
        for child in children {
            translation_keys(child, keys);
        }
    } else if let Some(component) = text.as_object() {
        for child in ["extra", "with", "separator"]
            .into_iter()
            .filter_map(|field| component.get(field))
        {
            translation_keys(child, keys);
        }
    }
}
