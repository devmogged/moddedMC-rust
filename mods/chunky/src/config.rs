use std::{fs, io, path::PathBuf, sync::Mutex};

#[derive(Clone, Copy, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Config {
    pub continue_on_restart: bool,
    pub force_load_existing_chunks: bool,
    pub silent: bool,
    pub update_interval: u32,
    pub player_pause_count: usize,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            continue_on_restart: false,
            force_load_existing_chunks: false,
            silent: false,
            update_interval: 1,
            player_pause_count: 0,
        }
    }
}

static CONFIG: std::sync::LazyLock<Mutex<Config>> = std::sync::LazyLock::new(Default::default);

pub(super) fn get() -> Config {
    *super::lock(&CONFIG)
}

pub(super) fn update(change: impl FnOnce(&mut Config)) {
    change(&mut super::lock(&CONFIG));
}

pub(super) fn reload() -> bool {
    let file = PathBuf::from(moddedmc_api::data_dir()).join("chunky.json");
    let candidate = match fs::read(&file) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Config::default()),
        Err(error) => Err(error),
    };
    match candidate {
        Ok(config) => {
            update(|live| *live = config);
            true
        }
        Err(error) => {
            moddedmc_api::warn(&format!(
                "[Chunky] Could not load {}: {error}",
                file.display()
            ));
            false
        }
    }
}
