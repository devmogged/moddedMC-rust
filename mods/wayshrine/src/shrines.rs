//! The world-wide shrine list and who has discovered what. Plain data, no host calls.
//!
//! Saved as tab-separated lines:
//!   S <key> <name>      a shrine
//!   D <player> <key>    a discovery
//! where `key` is `dimension/x/y/z`.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
    fs::{self, File},
    io::{self, Write as _},
    path::Path,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Site {
    pub dimension: String,
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

impl Site {
    pub fn key(&self) -> String {
        format!("{}/{}/{}/{}", self.dimension, self.x, self.y, self.z)
    }

    fn parse(key: &str) -> Option<Self> {
        let mut parts = key.rsplitn(4, '/');
        let z = parts.next()?.parse().ok()?;
        let y = parts.next()?.parse().ok()?;
        let x = parts.next()?.parse().ok()?;
        let dimension = parts.next()?.to_owned();
        Some(Self { dimension, x, y, z })
    }
}

#[derive(Clone, Debug)]
pub struct Shrine {
    pub site: Site,
    pub name: String,
}

#[derive(Default)]
pub struct Shrines {
    by_key: BTreeMap<String, Shrine>,
    /// (player, shrine key)
    discovered: BTreeSet<(String, String)>,
}

impl Shrines {
    pub fn load(text: &str) -> io::Result<Self> {
        let mut shrines = Self::default();
        let invalid = || io::Error::new(io::ErrorKind::InvalidData, "malformed shrine index");
        if !text.is_empty() && !text.ends_with('\n') {
            return Err(invalid());
        }
        for line in text.lines() {
            match line.split('\t').collect::<Vec<_>>().as_slice() {
                ["S", key, name] if !name.is_empty() => {
                    let site = Site::parse(key).ok_or_else(invalid)?;
                    if site.key() != *key
                        || site.dimension.split_once(':').is_none_or(|(ns, path)| {
                            ns.is_empty() || path.is_empty() || path.contains(':')
                        })
                        || shrines.by_key.contains_key(*key)
                    {
                        return Err(invalid());
                    }
                    shrines.by_key.insert(
                        (*key).to_owned(),
                        Shrine {
                            site,
                            name: (*name).to_owned(),
                        },
                    );
                }
                ["D", player, key] if !player.is_empty() => {
                    if !shrines
                        .discovered
                        .insert(((*player).to_owned(), (*key).to_owned()))
                    {
                        return Err(invalid());
                    }
                }
                _ => return Err(invalid()),
            }
        }
        if shrines
            .discovered
            .iter()
            .any(|(_, key)| !shrines.by_key.contains_key(key))
        {
            return Err(invalid());
        }
        Ok(shrines)
    }

    pub fn read_file(path: &Path) -> io::Result<Self> {
        match fs::read_to_string(path) {
            Ok(text) => Self::load(&text),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error),
        }
    }

    pub fn write_file(&self, path: &Path) -> io::Result<()> {
        // Never truncate the live index. A crash before the rename leaves the old
        // complete file in place; an abandoned temporary file is safe to overwrite.
        let temp = path.with_extension("tmp");
        let mut file = File::create(&temp)?;
        file.write_all(self.save().as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(temp, path)
    }

    pub fn save(&self) -> String {
        let mut out = String::new();
        for (key, shrine) in &self.by_key {
            let _ = writeln!(out, "S\t{key}\t{}", shrine.name);
        }
        for (player, key) in &self.discovered {
            let _ = writeln!(out, "D\t{player}\t{key}");
        }
        out
    }

    /// Adds a shrine, discovered by whoever placed it. Returns its name.
    pub fn add(&mut self, site: Site, owner: String) -> String {
        let key = site.key();
        let name = format!("Wayshrine {} {} {}", site.x, site.y, site.z);
        self.by_key.insert(
            key.clone(),
            Shrine {
                site,
                name: name.clone(),
            },
        );
        if !owner.is_empty() {
            self.discovered.insert((owner, key));
        }
        name
    }

    pub fn remove(&mut self, site: &Site) -> bool {
        let key = site.key();
        self.discovered.retain(|(_, k)| *k != key);
        self.by_key.remove(&key).is_some()
    }

    pub fn get(&self, site: &Site) -> Option<&Shrine> {
        self.by_key.get(&site.key())
    }

    /// Returns true if this is the player's first visit to an existing shrine.
    pub fn discover(&mut self, player: &str, site: &Site) -> bool {
        let key = site.key();
        self.by_key.contains_key(&key) && self.discovered.insert((player.to_owned(), key))
    }

    /// Shrines the player can travel to from `here`.
    pub fn known_by(&self, player: &str, here: &Site) -> Vec<Shrine> {
        let here = here.key();
        self.discovered
            .iter()
            .filter(|(p, key)| p == player && *key != here)
            .filter_map(|(_, key)| self.by_key.get(key).cloned())
            .collect()
    }

    /// The shrine behind a menu choice, only if this player has discovered it.
    pub fn travel_target(&self, player: &str, key: &str) -> Option<Shrine> {
        self.discovered
            .contains(&(player.to_owned(), key.to_owned()))
            .then(|| self.by_key.get(key).cloned())
            .flatten()
    }
}
