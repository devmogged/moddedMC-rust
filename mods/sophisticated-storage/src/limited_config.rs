//! Per-variant base stack capacity from the release's LimitedBarrelConfig.
use std::{collections::HashMap, sync::OnceLock};

use crate::blocks::{STORAGE, Storage};

#[derive(Default)]
struct Limits(HashMap<&'static str, u32>);

impl Limits {
    fn parse(bytes: &[u8]) -> Option<Self> {
        let json: serde_json::Value = serde_json::from_slice(bytes).ok()?;
        let mut limits = Self::default();
        for (id, entry) in json.as_object()? {
            let storage = STORAGE
                .iter()
                .find(|storage| storage.id == id && storage.is_limited())?;
            let Some(value) = entry.as_object()?.get("baseSlotLimitMultiplier") else {
                continue;
            };
            let multiplier = u32::try_from(value.as_u64()?).ok()?;
            if !(1..=8192).contains(&multiplier) {
                return None;
            }
            limits.0.insert(storage.id, multiplier);
        }
        Some(limits)
    }

    fn multiplier(&self, storage: &Storage) -> u32 {
        self.0
            .get(storage.id)
            .copied()
            .unwrap_or(storage.multiplier)
    }
}

static LIMITS: OnceLock<Limits> = OnceLock::new();

pub(crate) fn configure() {
    LIMITS.get_or_init(|| {
        match std::fs::read(moddedmc_api::data_dir().join("limited-barrels.json")) {
            Ok(bytes) => Limits::parse(&bytes).unwrap_or_else(|| {
                moddedmc_api::warn("Storage: invalid limited-barrels.json; using release defaults");
                Limits::default()
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Limits::default(),
            Err(_) => {
                moddedmc_api::warn(
                    "Storage: cannot read limited-barrels.json; using release defaults",
                );
                Limits::default()
            }
        }
    });
}

pub(crate) fn multiplier(storage: &Storage) -> u32 {
    if !storage.is_limited() {
        return storage.multiplier;
    }
    LIMITS
        .get()
        .map_or(storage.multiplier, |limits| limits.multiplier(storage))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn storage(id: &str) -> &'static Storage {
        STORAGE.iter().find(|storage| storage.id == id).unwrap()
    }

    #[test]
    fn each_limited_variant_has_its_own_multiplier_including_one() {
        let limits = Limits::parse(br#"{"sophisticatedstorage:limited_barrel_1":{"baseSlotLimitMultiplier":1},"sophisticatedstorage:limited_copper_barrel_1":{"baseSlotLimitMultiplier":8192}}"#).unwrap();
        let basic = storage("sophisticatedstorage:limited_barrel_1");
        assert_eq!(limits.multiplier(basic), 1);
        assert!(basic.is_limited());
        assert_eq!(
            limits.multiplier(storage("sophisticatedstorage:limited_copper_barrel_1")),
            8192
        );
        assert_eq!(
            limits.multiplier(storage("sophisticatedstorage:limited_barrel_2")),
            16
        );
        assert_eq!(limits.multiplier(storage("sophisticatedstorage:barrel")), 1);
    }

    #[test]
    fn invalid_variant_or_multiplier_is_rejected() {
        for value in ["0", "8193", "-1", "1.5", "true", "null", "\"1\""] {
            let bytes = format!(
                r#"{{"sophisticatedstorage:limited_barrel_1":{{"baseSlotLimitMultiplier":{value}}}}}"#
            );
            assert!(Limits::parse(bytes.as_bytes()).is_none());
        }
        assert!(
            Limits::parse(br#"{"sophisticatedstorage:barrel":{"baseSlotLimitMultiplier":2}}"#)
                .is_none()
        );
        assert!(
            Limits::parse(
                br#"{"sophisticatedstorage:limited_barrel_5":{"baseSlotLimitMultiplier":2}}"#
            )
            .is_none()
        );
    }
}
