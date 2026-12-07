//! Assets reachable from the jukebox song definitions in loaded native mods.

use super::{
    BTreeMap, BTreeSet, HashMap, HashSet, Pack, PathBuf, Value, io, read_shipped_asset,
    shipped_asset, sound_id, sound_references,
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

    pub(super) fn jukebox_assets(&mut self, roots: &[PathBuf]) -> io::Result<()> {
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

fn mod_songs(roots: &[PathBuf]) -> BTreeMap<(String, String), Value> {
    let mut songs = BTreeMap::new();
    // Match Pumpkin's directory aliases and last-pack-wins order.
    for root in roots {
        for directory in ["jukebox_song", "jukebox_songs"] {
            let mut ids = BTreeSet::new();
            crate::resources::list_in_root(root, directory, &mut ids);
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
                let file = root.join("data").join(namespace).join(path);
                if let Some(song) =
                    read_shipped_asset(&file).and_then(|bytes| serde_json::from_slice(&bytes).ok())
                {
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

#[cfg(test)]
mod tests {
    use std::{io::Cursor, path::Path};

    use super::super::{
        ASSET_ROOTS, File, ItemAssets, Pack, PoisonError, Read, SimpleFileOptions, Value, Write,
        ZipArchive, ZipWriter, add_asset_root, fs, json,
    };

    #[test]
    #[allow(clippy::too_many_lines)] // Keep the complete release-JAR fixture and its assertions together.
    fn jukebox_pack_selects_release_jar_dependencies() -> Result<(), Box<dyn std::error::Error>> {
        let root = std::env::temp_dir().join(format!("jukebox-pack-{}", uuid::Uuid::new_v4()));
        let song_dir = root.join("data/disc_fixture/jukebox_song/album");
        let lang_dir = root.join("assets/disc_fixture/lang");
        let manifest_dir = root.join("assets/disc_fixture/moddedmc");
        fs::create_dir_all(&song_dir)?;
        fs::create_dir_all(&lang_dir)?;
        fs::create_dir_all(&manifest_dir)?;
        fs::write(manifest_dir.join("local_sounds.json"), br#"["machine"]"#)?;
        fs::write(
            song_dir.join("single.json"),
            br#"{
            "sound_event":{"sound_id":"disc_fixture:music.single"},
            "description":{"translate":"disc.title","with":[{"translate":"disc.artist"}]},
            "length_in_seconds":5,"comparator_output":3
        }"#,
        )?;
        fs::write(
            song_dir.join("extra.json"),
            br#"{"sound_event":"disc_fixture:music.extra","description":"Extra",
                "length_in_seconds":5,"comparator_output":3}"#,
        )?;
        let audio_dir = root.join("assets/disc_audio/sounds");
        fs::create_dir_all(&audio_dir)?;
        fs::write(audio_dir.join("shipped.ogg"), b"shipped track")?;
        fs::write(
            lang_dir.join("en_us.json"),
            br#"{"disc.title":"Shipped title"}"#,
        )?;
        fs::write(
            root.join("assets/disc_fixture/sounds.json"),
            br#"{
            "music.extra":{"sounds":["disc_audio:shipped"]}
        }"#,
        )?;
        let event = json!({"sounds":[{"name":"disc_audio:single","type":"event","stream":true}]});
        let alias = json!({"sounds":[{"name":"disc_audio:tracks/single","stream":true}]});
        let jar = root.join("release.jar");
        write_release_jar(&jar, &event, &alias)?;

        let mut pack = Pack::default();
        for namespace in ["disc_fixture", "disc_audio"] {
            pack.jars.insert(
                namespace.into(),
                Some(ZipArchive::new(std::io::Cursor::new(
                    std::sync::Arc::from(fs::read(&jar)?),
                ))?),
            );
        }
        add_asset_root(root.clone());
        let result = pack
            .namespace_assets(
                &[],
                &[ItemAssets {
                    id: "disc_fixture:machine".into(),
                    model: "minecraft:item/paper".into(),
                    gauge: None,
                }],
            )
            .and_then(|()| pack.jukebox_assets(std::slice::from_ref(&root)));
        ASSET_ROOTS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&root);
        let encoded = pack.write_zip(Cursor::new(Vec::new()))?;
        drop(pack);
        fs::remove_dir_all(root)?;
        result?;

        let mut zip = ZipArchive::new(encoded)?;
        let mut json_file = |path: &str| -> Result<Value, Box<dyn std::error::Error>> {
            Ok(serde_json::from_reader(zip.by_name(path)?)?)
        };
        assert_eq!(
            json_file("assets/disc_fixture/sounds.json")?,
            json!({
                "music.single":event,
                "music.extra":{"sounds":["disc_audio:shipped"]},
                "machine":{"sounds":["disc_fixture:machine"],"subtitle":"subtitle.machine"}
            })
        );
        assert_eq!(
            json_file("assets/disc_audio/sounds.json")?,
            json!({"single":alias})
        );
        assert_eq!(
            json_file("assets/disc_fixture/lang/en_us.json")?,
            json!({
                "disc.title":"Shipped title","disc.artist":"Jar artist","subtitle.machine":"Machine runs"
            })
        );
        assert_eq!(
            json_file("assets/disc_fixture/lang/de_de.json")?,
            json!({"disc.title":"Jar German title"})
        );
        let samples: [(&str, &[u8]); 3] = [
            ("disc_audio/sounds/tracks/single.ogg", b"fixture track"),
            ("disc_audio/sounds/shipped.ogg", b"shipped track"),
            ("disc_fixture/sounds/machine.ogg", b"machine sound"),
        ];
        for (path, expected) in samples {
            let mut audio = Vec::new();
            zip.by_name(&format!("assets/{path}"))?
                .read_to_end(&mut audio)?;
            assert_eq!(audio, expected, "{path}");
        }
        assert!(zip.by_name("assets/disc_audio/sounds/other.ogg").is_err());
        Ok(())
    }

    fn write_release_jar(
        jar: &Path,
        event: &Value,
        alias: &Value,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let mut zip = ZipWriter::new(File::create(jar)?);
        let sounds = serde_json::to_vec(&json!({
            "music.single":event,
            "music.extra":{"sounds":["disc_audio:other"]},
            "unrelated":{"sounds":["disc_audio:other"]},
            "machine":{"sounds":["disc_fixture:machine"],"subtitle":"subtitle.machine"}
        }))?;
        let aliases = serde_json::to_vec(&json!({"single":alias}))?;
        for (path, bytes) in [
            ("assets/disc_fixture/sounds.json", sounds.as_slice()),
            ("assets/disc_audio/sounds.json", aliases.as_slice()),
            (
                "assets/disc_fixture/lang/en_us.json",
                br#"{"disc.title":"Jar title","disc.artist":"Jar artist","subtitle.machine":"Machine runs","unrelated":"Omit"}"#,
            ),
            (
                "assets/disc_fixture/lang/de_de.json",
                br#"{"disc.title":"Jar German title"}"#,
            ),
            (
                "assets/disc_audio/sounds/tracks/single.ogg",
                b"fixture track",
            ),
            ("assets/disc_audio/sounds/other.ogg", b"unrelated track"),
            ("assets/disc_audio/sounds/shipped.ogg", b"jar track"),
            ("assets/disc_fixture/sounds/machine.ogg", b"machine sound"),
        ] {
            zip.start_file(path, SimpleFileOptions::default())?;
            zip.write_all(bytes)?;
        }
        zip.finish()?;
        Ok(())
    }
}
