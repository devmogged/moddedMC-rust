use super::{HashSet, Pack, Value, read_shipped_asset, shipped_asset, valid_model};
use crate::content_pack::jukebox::translation_keys;

impl Pack {
    pub(super) fn advancement_assets(&mut self, namespace: &str) {
        let path = format!("assets/{namespace}/moddedmc/local_advancements.json");
        let Some(bytes) = shipped_asset(&path).and_then(|file| read_shipped_asset(&file)) else {
            return;
        };
        let Ok(names) = serde_json::from_slice::<Vec<String>>(&bytes) else {
            tracing::warn!("moddedmc: invalid local advancement catalog {path}");
            return;
        };
        let displays: Vec<Value> = names
            .iter()
            .filter(|name| valid_model(&format!("{namespace}:{name}")))
            .filter_map(|name| {
                let path = format!("data/{namespace}/advancement/{name}.json");
                let bytes = read_shipped_asset(&shipped_asset(&path)?)?;
                let mut definition: Value = serde_json::from_slice(&bytes).ok()?;
                definition.as_object_mut()?.remove("display")
            })
            .collect();
        let mut keys = HashSet::new();
        for display in &displays {
            translation_keys(&display["title"], &mut keys);
            translation_keys(&display["description"], &mut keys);
            if let Some((source, name)) = display["background"]
                .as_str()
                .filter(|id| valid_model(id))
                .and_then(|id| id.split_once(':'))
            {
                let path = format!("assets/{source}/textures/{name}.png");
                if let Some(bytes) = self.read_asset(source, &path) {
                    self.files.insert(path, bytes);
                }
            }
        }
        self.translations(namespace, &keys, true);
    }
}
