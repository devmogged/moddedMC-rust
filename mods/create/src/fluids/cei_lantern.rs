//! CEI Fabric 2.5.4 lantern exposes a single ordinary-XP tank opposite its facing.
use moddedmc_api::{
    Pos,
    content::{Content, World},
};
use std::sync::OnceLock;

use super::{flow_runtime::EndpointKind, smart_tank, tank::TankInventory};

pub(super) const ID: &str = "create_enchantment_industry:experience_lantern";
const XP: &str = "create_enchantment_industry:experience";
const DEFAULT_CAPACITY: u32 = 1000;

fn parse_capacity(value: &serde_json::Value) -> u32 {
    value["experienceLanternFluidCapacity"]
        .as_u64()
        .filter(|&n| (100..=i32::MAX as u64).contains(&n))
        .map_or(DEFAULT_CAPACITY, |n| n as u32)
}

pub(super) fn capacity() -> u32 {
    if cfg!(test) {
        return DEFAULT_CAPACITY;
    }
    static CAPACITY: OnceLock<u32> = OnceLock::new();
    *CAPACITY.get_or_init(|| {
        let Some(root) = moddedmc_api::data_dir().parent() else {
            return DEFAULT_CAPACITY;
        };
        std::fs::read(root.join("create-enchantment-industry").join("fluids.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .map(|value| parse_capacity(&value))
            .unwrap_or(DEFAULT_CAPACITY)
    })
}

pub(super) fn states(content: Content) -> impl Iterator<Item = (u32, EndpointKind)> {
    ["down", "up", "north", "south", "west", "east"]
        .into_iter()
        .enumerate()
        .flat_map(move |(face, facing)| {
            (0..16).filter_map(move |light| {
                content
                    .state(&format!("{ID}[facing={facing},light={light}]"))
                    .map(|state| (state, EndpointKind::CeiLantern(face as u8)))
            })
        })
}

pub(super) fn accepts(fluid: &str) -> bool {
    fluid == XP
}

pub(super) fn load(world: World<'_>, pos: Pos) -> Option<TankInventory> {
    load_tag(&smart_tank::read(world, pos)?)
}

pub(super) fn load_tag(
    data: &std::collections::HashMap<String, fastnbt::Value>,
) -> Option<TankInventory> {
    let tank = smart_tank::load(data, capacity())?;
    (tank.fluid().is_none_or(|fluid| accepts(&fluid.id))).then_some(tank)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lantern_endpoint_uses_released_capacity_bounds() {
        let capacity =
            |n: i64| parse_capacity(&serde_json::json!({"experienceLanternFluidCapacity":n}));
        assert_eq!(capacity(2000), 2000);
        assert_eq!(capacity(100), 100);
        assert_eq!(capacity(99), 1000);
        assert_eq!(capacity(i64::from(i32::MAX) + 1), 1000);
    }
}
