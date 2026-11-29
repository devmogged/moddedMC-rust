//! Devices and packs, kept as one JSON file in the app data dir.

use std::{path::PathBuf, sync::Mutex};

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Route {
    Local,
    Tailscale,
    Ssh,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub route: Route,
    /// Tailscale name or IP, or the SSH destination (`user@host`).
    #[serde(default)]
    pub host: String,
    #[serde(default = "agent_port")]
    pub port: u16,
}

pub fn agent_port() -> u16 {
    25599
}

#[derive(Serialize, Deserialize, Default, Clone)]
struct Data {
    #[serde(default)]
    devices: Vec<Device>,
    #[serde(default)]
    next_device_id: u64,
    /// `pack.toml` paths.
    #[serde(default)]
    packs: Vec<String>,
}

pub struct Store {
    path: PathBuf,
    data: Mutex<Data>,
    /// Set when the settings file exists but couldn't be read, so saving would erase it.
    unreadable: Option<String>,
}

impl Store {
    pub fn load(dir: PathBuf) -> Self {
        let path = dir.join("app.json");
        let (data, unreadable) = match std::fs::read(&path) {
            Ok(bytes) => match serde_json::from_slice(&bytes) {
                Ok(data) => (data, None),
                // Set the corrupt file aside so the owner can recover it, then start empty.
                Err(err) => match std::fs::rename(&path, path.with_extension("json.unreadable")) {
                    Ok(()) => (Data::default(), None),
                    Err(rename) => (Data::default(), Some(format!("{err}; {rename}"))),
                },
            },
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => (Data::default(), None),
            Err(err) => (Data::default(), Some(err.to_string())),
        };
        Self {
            path,
            data: Mutex::new(data),
            unreadable,
        }
    }

    fn data(&self) -> std::sync::MutexGuard<'_, Data> {
        self.data.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Applies `change` to a copy and keeps it only once it is saved.
    fn update<R>(&self, change: impl FnOnce(&mut Data) -> Result<R, String>) -> Result<R, String> {
        let mut data = self.data();
        let mut next = data.clone();
        let out = change(&mut next)?;
        self.save(&next)?;
        *data = next;
        Ok(out)
    }

    fn save(&self, data: &Data) -> Result<(), String> {
        if let Some(err) = &self.unreadable {
            return Err(format!(
                "Settings file {} could not be read ({err}); not overwriting it.",
                self.path.display()
            ));
        }
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let json = serde_json::to_vec_pretty(data).map_err(|e| e.to_string())?;
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, json).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &self.path).map_err(|e| e.to_string())
    }

    /// The local machine first, then the devices the owner added.
    pub fn devices(&self) -> Vec<Device> {
        let mut devices = vec![Device {
            id: "local".into(),
            name: "This PC".into(),
            route: Route::Local,
            host: String::new(),
            port: agent_port(),
        }];
        devices.extend(self.data().devices.iter().cloned());
        devices
    }

    pub fn device(&self, id: &str) -> Option<Device> {
        self.devices().into_iter().find(|d| d.id == id)
    }

    pub fn add_device(&self, mut device: Device) -> Result<Device, String> {
        self.update(|data| {
            let base = device.id.clone();
            loop {
                data.next_device_id = data
                    .next_device_id
                    .checked_add(1)
                    .ok_or("Device IDs exhausted.")?;
                device.id = format!("{base}-{}", data.next_device_id);
                if !data.devices.iter().any(|d| d.id == device.id) {
                    break;
                }
            }
            data.devices.push(device.clone());
            Ok(device)
        })
    }

    pub fn remove_device(&self, id: &str) -> Result<(), String> {
        self.update(|data| {
            data.devices.retain(|d| d.id != id);
            Ok(())
        })
    }

    pub fn packs(&self) -> Vec<String> {
        self.data().packs.clone()
    }

    pub fn add_pack(&self, path: String) -> Result<(), String> {
        self.update(|data| {
            if !data.packs.contains(&path) {
                data.packs.push(path);
            }
            Ok(())
        })
    }

    pub fn remove_pack(&self, path: &str) -> Result<(), String> {
        self.update(|data| {
            data.packs.retain(|p| p != path);
            Ok(())
        })
    }
}

/// A stable id from a display name: lowercase letters and digits joined by `-`.
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_name_devices_keep_independent_ids_even_after_removal() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::load(dir.path().to_path_buf());
        let device = |host: &str| Device {
            id: "my-server".into(),
            name: "My Server".into(),
            route: Route::Ssh,
            host: host.into(),
            port: agent_port(),
        };
        let first = store.add_device(device("host-one")).unwrap();
        let second = store.add_device(device("host-two")).unwrap();
        assert_ne!(first.id, second.id);
        assert_eq!(store.device(&first.id).unwrap().host, "host-one");
        assert_eq!(store.device(&second.id).unwrap().host, "host-two");
        store.remove_device(&first.id).unwrap();
        drop(store);

        let store = Store::load(dir.path().to_path_buf());
        let third = store.add_device(device("host-three")).unwrap();
        assert_ne!(third.id, first.id);
        assert_ne!(third.id, second.id);
        assert!(store.device(&first.id).is_none());
    }

    #[test]
    fn unreadable_settings_are_set_aside_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("app.json"), b"{ not json").unwrap();
        let store = Store::load(dir.path().to_path_buf());
        store.add_pack("pack.toml".into()).unwrap();
        let kept = std::fs::read(dir.path().join("app.json.unreadable")).unwrap();
        assert_eq!(kept, b"{ not json");
    }

    #[test]
    fn failed_save_leaves_memory_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        // A directory where the file belongs makes every save fail.
        let store = Store::load(dir.path().join("app.json"));
        std::fs::create_dir_all(dir.path().join("app.json").join("app.json")).unwrap();
        assert!(store.add_pack("pack.toml".into()).is_err());
        assert!(store.packs().is_empty());
    }
}
