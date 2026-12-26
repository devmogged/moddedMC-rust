//! Transient ordinary coupling presentation. The real native cart linkage and
//! inventory payment stay in the graph; the companion interpolates the two
//! identified carts using the original model parts each render frame.

use std::{
    collections::{HashMap, HashSet},
    sync::{Mutex, PoisonError},
};

use fastnbt::nbt;
use moddedmc_api::{content::World, entities::Entity, stacks::ItemDisplay};

use crate::display_model::ModelDisplay;

use super::{CartId, Link};

use crate::release_display_parts::minecart_coupling::{ATTACHMENT, CONNECTOR, RING};
const MODELS: [&str; 5] = [ATTACHMENT, RING, ATTACHMENT, RING, CONNECTOR];

type PairKey = (CartId, CartId);
type Visible = HashMap<(usize, PairKey), Pair>;
static VISUALS: Mutex<Option<Visible>> = Mutex::new(None);

#[derive(Default)]
struct Pair {
    parts: [ModelDisplay; 5],
    ids: [i32; 2],
    identities: [String; 5],
}

fn marker(model: &str, pair: PairKey, ids: [i32; 2], part: u8) -> Option<Vec<u8>> {
    fastnbt::to_bytes(&nbt!({
        "id": "minecraft:paper",
        "count": 1i32,
        "components": {
            "minecraft:item_model": model,
            "minecraft:custom_data": {
                "create:minecart_coupling": {
                    "first": crate::advancements::encode_owner(pair.0),
                    "second": crate::advancements::encode_owner(pair.1),
                    "first_id": ids[0],
                    "second_id": ids[1],
                    "part": i32::from(part),
                },
            },
        },
    }))
    .ok()
}

fn carrier_pose(position: [f64; 3]) -> ItemDisplay {
    // Older/non-negotiated clients must not draw an unposed fitting at the
    // cart center. The negotiated renderer computes its complete local pose.
    ItemDisplay {
        position,
        rotation: [0.0, 0.0, 0.0, 1.0],
        scale: 0.0,
        context: 0,
        interpolation: 1,
    }
}

pub(super) fn show(world: World<'_>, link: &Link, carts: [Entity<'_>; 2]) -> bool {
    if link.structure || link.first == link.second {
        return false;
    }
    let (Some(first), Some(second)) = (carts[0].view(), carts[1].view()) else {
        return false;
    };
    let positions = [first.position, second.position];
    if !positions.iter().flatten().all(|v| v.is_finite()) {
        return false;
    }
    let ids = carts.map(Entity::id);
    if ids[0] <= 0 || ids[1] <= 0 || ids[0] == ids[1] {
        return false;
    }
    let key = (link.first, link.second);
    let mut visuals = VISUALS.lock().unwrap_or_else(PoisonError::into_inner);
    let pair = visuals
        .get_or_insert_with(HashMap::new)
        .entry((world.id(), key))
        .or_default();
    if pair.ids != ids {
        pair.ids = ids;
        for (part, (identity, model)) in pair.identities.iter_mut().zip(MODELS).enumerate() {
            *identity = format!("{model}@{}:{}:{part}", ids[0], ids[1]);
        }
    }
    for (part, ((display, identity), model)) in pair
        .parts
        .iter_mut()
        .zip(&pair.identities)
        .zip(MODELS)
        .enumerate()
    {
        // Native tracked displays stay in their endpoint's loaded cell. The
        // connector follows the first cart; its local nonuniform pose is
        // extracted against the two exact client entities, not a guessed gap.
        let endpoint = usize::from(matches!(part, 2 | 3));
        let pose = carrier_pose(positions[endpoint]);
        display.show_item(world, identity, &pose, None, || {
            marker(model, key, ids, part as u8)
        });
    }
    true
}

pub(super) fn retain(world: World<'_>, visible: &HashSet<PairKey>) {
    let mut visuals = VISUALS.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(visuals) = visuals.as_mut() {
        visuals.retain(|(world_id, pair_key), pair| {
            if *world_id != world.id() || visible.contains(pair_key) {
                return true;
            }
            for part in &mut pair.parts {
                part.clear(world);
            }
            false
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fastnbt::Value;

    #[test]
    fn ordinary_carrier_is_hidden_without_negotiated_local_pose() {
        let position = [3.5, 90.0, -7.5];
        let pose = carrier_pose(position);
        assert_eq!(pose.position, position);
        assert_eq!(pose.scale.to_bits(), 0);
        assert_eq!(pose.rotation, [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(pose.context, 0);
        assert_eq!(pose.interpolation, 1);
    }

    #[test]
    fn ordinary_pair_markers_keep_distinct_exact_endpoints_and_part_identity() -> Result<(), &'static str> {
        let pair = ([0xfe; 16], [0x81; 16]);
        for (part, model) in MODELS.into_iter().enumerate() {
            let bytes = marker(model, pair, [17, 23], part as u8).ok_or("missing marker")?;
            let data: Value = fastnbt::from_bytes(&bytes).map_err(|_| "invalid marker")?;
            assert_eq!(data, nbt!({
                "id": "minecraft:paper", "count": 1i32,
                "components": {
                    "minecraft:item_model": model,
                    "minecraft:custom_data": {"create:minecart_coupling": {
                        "first": crate::advancements::encode_owner(pair.0),
                        "second": crate::advancements::encode_owner(pair.1),
                        "first_id": 17i32, "second_id": 23i32, "part": part as i32,
                    }},
                },
            }));
        }
        Ok(())
    }
}
