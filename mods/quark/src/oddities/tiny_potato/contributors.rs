//! Server-owned contributor tier snapshot. Admission never performs I/O or
//! accepts tier data supplied by a client.
use std::{
    collections::HashMap,
    fs::File,
    io::Read,
    sync::{LazyLock, RwLock},
};

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, equipment, items, lifecycle,
};

use super::ID;

const MAX_PROPERTIES_BYTES: u64 = 256 * 1024;
static TIERS: LazyLock<RwLock<HashMap<String, i32>>> = LazyLock::new(Default::default);

fn parse(text: &str) -> HashMap<String, i32> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.starts_with(['#', '!']) {
                return None;
            }
            let (name, tier) = line.split_once(['=', ':'])?;
            let name = name.trim();
            if name.is_empty()
                || name.len() > 16
                || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
            {
                return None;
            }
            Some((name.to_ascii_lowercase(), tier.trim().parse().ok()?))
        })
        .collect()
}

fn reload_snapshot() {
    let Ok(file) = File::open(moddedmc_api::data_dir().join("contributors.properties")) else {
        return;
    };
    let mut bytes = Vec::new();
    if file
        .take(MAX_PROPERTIES_BYTES + 1)
        .read_to_end(&mut bytes)
        .is_err()
        || bytes.len() as u64 > MAX_PROPERTIES_BYTES
    {
        return;
    }
    let Ok(text) = std::str::from_utf8(&bytes) else {
        return;
    };
    *TIERS
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = parse(text);
}

fn eligible(tiers: &HashMap<String, i32>, profile: Option<(&str, [u8; 16])>, slot: i32) -> bool {
    slot == equipment::Slot::Head as i32
        && profile.is_some_and(|(name, _)| {
            tiers
                .get(&name.to_ascii_lowercase())
                .is_some_and(|tier| *tier > 0)
        })
}

fn admission(profile: Option<(&str, [u8; 16])>, _: &[u8], slot: i32) -> bool {
    eligible(
        &TIERS
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
        profile,
        slot,
    )
}

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    equipment::require()?.require_player_equipment_admission()?;
    items::require_block_defaults()?;
    lifecycle::require()?.require_player_join()?;
    Ok(())
}

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let invalid = |_| RegistrationError::InvalidDefinition;
    reload_snapshot();
    lifecycle::require()
        .map_err(invalid)?
        .on_player_join(reg, |_, _, _| reload_snapshot())?;
    let defaults = fastnbt::to_bytes(&fastnbt::nbt!({
        "id": "minecraft:paper",
        "count": 1i32,
        "components": {"minecraft:equippable": {
            "slot": "head",
            "allowed_entities": ["minecraft:player"],
            "damage_on_hurt": 0i8
        }}
    }))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    items::require_block_defaults()
        .map_err(invalid)?
        .set(reg, ID, &defaults)?;
    equipment::require()
        .map_err(invalid)?
        .on_player_equipment_admission(reg, ID, admission)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_positive_tier_profiles_can_wear_head_equipment() {
        let tiers =
            parse("# official snapshot\nTestClient=2\nZero=0\nNegative=-1\nMalformed=foo\n");
        let head = equipment::Slot::Head as i32;
        let profile = |name| Some((name, [0; 16]));
        assert!(eligible(&tiers, profile("TESTclient"), head));
        for name in ["Zero", "Negative", "Missing", "Malformed"] {
            assert!(!eligible(&tiers, profile(name), head));
        }
        assert!(!eligible(&tiers, None, head));
        assert!(!eligible(
            &tiers,
            profile("TestClient"),
            equipment::Slot::Chest as i32
        ));
    }
}
