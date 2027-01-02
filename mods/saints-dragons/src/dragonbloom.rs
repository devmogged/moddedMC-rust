//! DragonbloomBlock, DragonbloomSproutBlock and DragonbloomSproutBlockEntity (1.0.0c).
use std::{collections::HashMap, sync::OnceLock};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    block_physics::{self, PistonReaction, StatePredicates},
    content::{
        self, Block, BlockMaterial, BlockUpdate, CloneItemResult, CollisionBox, Content, State,
        World, WorldExtension, placement,
    },
    effects::SOUND_BLOCKS,
    entities::{Entities, EntitiesExtension},
    fluid_world,
    interaction::{UseOnBlock, UseResult},
    items::{self, Item},
};
use serde::Deserialize;

use crate::{CONTENT, EFFECTS};

pub const SEED: &str = "saintsdragons:dragonbloom_seed";
pub const BLOOM: &str = "saintsdragons:dragonbloom";
const SPROUT: &str = "saintsdragons:dragonbloom_unbloomed";
const RAW: &str = "saintsdragons:raw_dragonbloom";
const SPORE: &str = "minecraft:spore_blossom";
const GROWTH_TICKS: i64 = 20 * 60 * 20;

pub fn require(content: Content, entities: Entities) -> Result<(), InterfaceUnavailable> {
    entities.require_extension(EntitiesExtension::MayBuild)?;
    content.require_extension(WorldExtension::SupportFaces)?;
    content.require_extension(WorldExtension::CompareTransition)?;
    content.require_extension(WorldExtension::ContentEntityReplacement)?;
    content.require_block_itemless()?;
    content.require_block_entityless()?;
    content.require_state_shapes()?;
    content.require_can_survive()?;
    content.require_clone_item()?;
    content.require_active_entity_tick_end()?;
    block_physics::require()?.require_state_predicates()?;
    placement::require()?;
    fluid_world::require()?;
    items::require_block_defaults()?;
    Ok(())
}

pub fn register(
    reg: &mut Registry<'_>,
    item: &Item<'_>,
    defaults: &[u8],
) -> Result<(), RegistrationError> {
    let invalid = RegistrationError::InvalidDefinition;
    let content = CONTENT.get().ok_or(invalid)?;
    let physics = block_physics::require().map_err(|_| invalid)?;
    for (id, display_name, model) in [
        (
            SPROUT,
            "Unbloomed Dragonbloom",
            "saintsdragons:block/unblossomed_dragonbloom",
        ),
        (BLOOM, item.display_name, "saintsdragons:block/dragonbloom"),
    ] {
        content.add_block(
            reg,
            &Block {
                id,
                display_name,
                entity: if id == SPROUT { SPROUT } else { "" },
                item_model: if id == BLOOM { item.model } else { "" },
                states: &[State {
                    properties: "",
                    physical: SPORE,
                    model: if cfg!(feature = "original-assets") {
                        model
                    } else {
                        "minecraft:block/spore_blossom"
                    },
                    rotating_model: "",
                    x: 0,
                    y: 0,
                    orientation: [0., 0., 0., 1.],
                    shape: &[],
                }],
            },
            None,
        )?;
        content.set_block_material(
            reg,
            id,
            &BlockMaterial {
                template: SPORE,
                hardness: None,
                map_color: None,
            },
        )?;
        content.set_state_shapes(
            reg,
            id,
            &[],
            &[CollisionBox {
                min: [1. / 16., 0., 1. / 16.],
                max: [15. / 16., 1., 15. / 16.],
            }],
            None,
        )?;
        physics.set_state_predicates(
            reg,
            id,
            StatePredicates {
                piston: Some(PistonReaction::Destroy),
                ..Default::default()
            },
        )?;
    }
    content.set_block_itemless(reg, SPROUT, Some(SEED))?;
    content.set_block_entityless(reg, BLOOM)?;
    // The release block and processed item share a name. Use its generated
    // paper item for the processed stack, but never allow it to place a bloom.
    items::require_block_defaults()
        .map_err(|_| invalid)?
        .set(reg, BLOOM, defaults)?;
    placement::require()
        .map_err(|_| invalid)?
        .set(reg, BLOOM, |_| None, |_| false, false)?;
    content.on_clone_item(reg, |_, _, state, _| {
        if !ids().is_some_and(|ids| ids.bloom == state) {
            return CloneItemResult::Default;
        }
        fastnbt::to_bytes(&HashMap::from([
            ("id", Value::String(RAW.into())),
            ("count", Value::Int(1)),
        ]))
        .map_or(CloneItemResult::Empty, CloneItemResult::Stack)
    })?;
    content.on_can_survive(reg, |world, pos, state| {
        !ids().is_some_and(|ids| state == ids.sprout || state == ids.bloom) || supported(world, pos)
    })?;
    content.on_active_entity_tick_end(reg, &[SPROUT], tick)
}

struct States {
    sprout: u32,
    bloom: u32,
}

fn ids() -> Option<&'static States> {
    static IDS: OnceLock<States> = OnceLock::new();
    if let Some(ids) = IDS.get() {
        return Some(ids);
    }
    let content = CONTENT.get()?;
    let sprout = content.state(SPROUT)?;
    let bloom = content.state(BLOOM)?;
    Some(IDS.get_or_init(|| States { sprout, bloom }))
}

// SporeBlossomBlock.canSurvive checks the downward center of the ceiling.
fn supported(world: World<'_>, pos: Pos) -> bool {
    world.can_support_center(pos.offset(0, 1, 0), 0) == Some(true) && !world.is_water(pos)
}

pub fn plant(click: &mut UseOnBlock<'_>) -> UseResult {
    let (Some(player), Some(ids), Ok(fluids)) = (click.player, ids(), fluid_world::require())
    else {
        return UseResult::Fail;
    };
    if !player.may_build() || click.stack.count() == 0 {
        return UseResult::Fail;
    }
    let world = click.world;
    let mut pos = click.position;
    let Some(mut cell) = fluids.inspect(world, pos) else {
        return UseResult::Fail;
    };
    if !cell.replaceable {
        let Some(&(x, y, z)) = [
            (0, -1, 0),
            (0, 1, 0),
            (0, 0, -1),
            (0, 0, 1),
            (-1, 0, 0),
            (1, 0, 0),
        ]
        .get(usize::from(click.face)) else {
            return UseResult::Fail;
        };
        pos = pos.offset(x, y, z);
        let Some(target) = fluids.inspect(world, pos) else {
            return UseResult::Fail;
        };
        cell = target;
    }
    if !cell.replaceable
        || !supported(world, pos)
        || !world.compare_transition(
            BlockUpdate {
                position: pos,
                state: ids.sprout,
                flags: content::UPDATE_ALL,
            },
            cell.state,
            Some(("minecraft:block_place", pos.center(), Some(player.id()))),
        )
    {
        return UseResult::Fail;
    }
    if !click.creative {
        click.stack.shrink(1);
    }
    if let Some(effects) = EFFECTS.get() {
        effects.play_sound(
            world,
            pos.center(),
            "minecraft:block.spore_blossom.place",
            SOUND_BLOCKS,
            1.,
            0.8,
        );
    }
    UseResult::Success
}

#[derive(Deserialize)]
struct Sprout {
    #[serde(default, rename = "BloomsAt")]
    blooms_at: i64,
}

#[derive(Debug, PartialEq)]
enum Growth {
    Initialize(Vec<u8>),
    Wait,
    Bloom,
}

fn growth(nbt: &[u8], now: i64) -> Option<Growth> {
    let sprout: Sprout = fastnbt::from_bytes(nbt).ok()?;
    if sprout.blooms_at == 0 {
        let mut fields: HashMap<String, Value> = fastnbt::from_bytes(nbt).ok()?;
        fields.insert(
            "BloomsAt".into(),
            Value::Long(now.checked_add(GROWTH_TICKS)?),
        );
        Some(Growth::Initialize(fastnbt::to_bytes(&fields).ok()?))
    } else if now >= sprout.blooms_at {
        Some(Growth::Bloom)
    } else {
        Some(Growth::Wait)
    }
}

fn tick(world: World<'_>, now: i64, pos: Pos, state: u32, incarnation: u64) {
    let (Some(ids), Some(before)) = (ids(), world.entity_snapshot(pos)) else {
        return;
    };
    if state != ids.sprout || before.state != state || before.incarnation != incarnation {
        return;
    }
    match growth(&before.nbt, now) {
        Some(Growth::Initialize(saved)) => {
            world.compare_entity(pos, &before, &saved);
        }
        Some(Growth::Bloom) => {
            world.compare_replace_entity(pos, &before, ids.bloom, None);
        }
        Some(Growth::Wait) | None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_active_tick_sets_one_absolute_deadline_and_preserves_other_fields() {
        let mut fields = HashMap::from([
            ("id".to_owned(), Value::String(SPROUT.into())),
            ("x".to_owned(), Value::Int(9)),
        ]);
        for start in [None, Some(0_i64)] {
            if let Some(start) = start {
                fields.insert("BloomsAt".into(), Value::Long(start));
            }
            let bytes = fastnbt::to_bytes(&fields).unwrap();
            let Some(Growth::Initialize(saved)) = growth(&bytes, 123) else {
                panic!()
            };
            let mut saved_fields: HashMap<String, Value> = fastnbt::from_bytes(&saved).unwrap();
            assert_eq!(saved_fields.remove("BloomsAt"), Some(Value::Long(24123)));
            fields.remove("BloomsAt");
            assert_eq!(saved_fields, fields);
            assert_eq!(growth(&saved, 24122), Some(Growth::Wait));
            assert_eq!(growth(&saved, 24123), Some(Growth::Bloom));
            assert_eq!(growth(&saved, 50000), Some(Growth::Bloom));
        }
    }

    #[test]
    fn invalid_snapshot_is_never_overwritten() {
        assert_eq!(growth(&[0xff], 1), None);
    }
}
