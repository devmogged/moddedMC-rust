//! Persistent fish state travels through the native bucket's mod data compound.
use fastnbt::Value;
use moddedmc_api::{
    RegistrationError, Registry,
    entities::Entity,
    items::{self, Item},
    mobs,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

const COD_BUCKET_CARRIER: &str = "minecraft:cod_bucket";

/// 1.22.9 creates these buckets with stacksTo(1) and no food. Keep the
/// modern cod bucket's capture and release behavior, not its nutrition.
pub(super) fn register_cod_carrier(
    reg: &mut Registry<'_>,
    id: &str,
    display_name: &str,
) -> Result<(), RegistrationError> {
    let item = Item {
        id,
        display_name,
        carrier: COD_BUCKET_CARRIER,
        model: "minecraft:item/cod_bucket",
    };
    let stack = cod_bucket_defaults()?;
    items::require_defaults_with_removals()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add_item(reg, &item, &stack)
}

fn cod_bucket_defaults() -> Result<Vec<u8>, RegistrationError> {
    let components = crate::MobNbt::from([(
        "!minecraft:food".into(),
        Value::Compound(crate::MobNbt::new()),
    )]);
    fastnbt::to_bytes(&crate::MobNbt::from([
        ("id".into(), Value::String(COD_BUCKET_CARRIER.into())),
        ("components".into(), Value::Compound(components)),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)
}

#[derive(Serialize, Deserialize)]
struct FishState {
    state: String,
}

pub(super) fn load<T: DeserializeOwned>(mob: Entity<'_>, key: &str) -> Option<T> {
    if let Some(data) = mob.data(key) {
        let stored: FishState = fastnbt::from_bytes(&data).ok()?;
        return serde_json::from_str(&stored.state).ok();
    }
    // Worlds saved before the bucket binding stored the same state in Mobs.
    serde_json::from_slice(&mobs::require().ok()?.state(mob)?).ok()
}

pub(super) fn save<T: Serialize>(mob: Entity<'_>, key: &str, state: &T) -> bool {
    let Ok(state) = serde_json::to_string(state) else {
        return false;
    };
    fastnbt::to_bytes(&FishState { state }).is_ok_and(|bytes| mob.set_data(key, &bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cod_bucket_patch_only_removes_the_inherited_food_component() {
        let bytes = cod_bucket_defaults().unwrap();
        let decoded: crate::MobNbt = fastnbt::from_bytes(&bytes).unwrap();
        let expected = crate::MobNbt::from([
            ("id".into(), Value::String("minecraft:cod_bucket".into())),
            (
                "components".into(),
                Value::Compound(crate::MobNbt::from([(
                    "!minecraft:food".into(),
                    Value::Compound(crate::MobNbt::new()),
                )])),
            ),
        ]);
        assert_eq!(decoded, expected);
    }
}
