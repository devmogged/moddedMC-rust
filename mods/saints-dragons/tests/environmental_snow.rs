use serde_json::Value;
use std::{fs, path::Path};

#[test]
fn atroxiia_has_current_environmental_tags_without_changing_ravagers() {
    for name in ["immune_to_freezing", "powder_snow_walkable_mobs"] {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/data/minecraft/tags/entity_type")
            .join(format!("{name}.json"));
        let bytes = fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let tag: Value = serde_json::from_slice(&bytes).expect("valid entity type tag");
        assert!(!tag["replace"].as_bool().unwrap_or(false), "{name}");
        let values = tag["values"].as_array().expect("tag values");
        assert!(
            values.iter().any(|v| v == "saintsdragons:atroxiia"),
            "{name}"
        );
        assert!(!values.iter().any(|v| v == "minecraft:ravager"), "{name}");
    }
}
