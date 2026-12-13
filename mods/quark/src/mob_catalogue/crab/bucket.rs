//! Bucketable data for a land animal. Quark replaces the default mob tag,
//! keeping only Variant and NoSpike. The stack's custom name is independent.
use fastnbt::Value;
use moddedmc_api::{
    abi::{self, BlockUpdate},
    effects::SOUND_NEUTRAL,
    entities::Entity,
    equipment::vanilla_spawn_reason,
    fluid_world,
    interaction::{UseMob, UseOnBlock, UseResult},
    mobs,
};
use serde::Deserialize;

use super::{CONTENT, HOST, Host, ID, State, model};
use crate::{adjacent, is_air};

#[derive(Default, Deserialize)]
#[serde(default)]
struct Stack {
    components: Components,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Components {
    #[serde(rename = "minecraft:bucket_entity_data")]
    data: Option<BucketData>,
    #[serde(rename = "minecraft:custom_name")]
    name: Option<Value>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
struct BucketData {
    variant: i32,
    no_spike: bool,
}

#[derive(Deserialize)]
struct MobName {
    #[serde(rename = "CustomName")]
    name: Option<Value>,
}

fn filled(state: State, name: Option<Value>) -> Option<Vec<u8>> {
    let mut components = fastnbt::nbt!({
        "minecraft:bucket_entity_data": {
            "Variant": state.variant,
            "NoSpike": i8::from(state.no_spike),
        },
    });
    if let Some(name) = name
        && let Value::Compound(fields) = &mut components
    {
        fields.insert("minecraft:custom_name".to_owned(), name);
    }
    fastnbt::to_bytes(&fastnbt::nbt!({
        "id": "quark:crab_bucket", "count": 1, "components": components
    }))
    .ok()
}

pub(super) fn capture(
    host: &Host,
    click: &mut UseMob<'_>,
    mob: Entity<'_>,
    player: Entity<'_>,
) -> UseResult {
    let (Some(before), Some(held), Some(view)) =
        (host.mobs.state(mob), click.stack.read(), mob.view())
    else {
        return UseResult::Fail;
    };
    let Some(state) = State::decode(&before).filter(|s| !s.captured) else {
        return UseResult::Fail;
    };
    let Some(name) = mobs::require_storage()
        .ok()
        .and_then(|storage| storage.save(mob))
        .and_then(|data| fastnbt::from_bytes::<MobName>(&data).ok())
    else {
        return UseResult::Fail;
    };
    let Some(bucket) = filled(state, name.name) else {
        return UseResult::Fail;
    };
    if click.creative {
        if !click.give(&bucket) {
            return UseResult::Fail;
        }
    } else {
        // A crash between committing the new bucket and discarding the carrier
        // must not leave a second catchable crab after reload.
        let captured = State {
            captured: true,
            ..state
        };
        if click.stack.count() != 1
            || !fastnbt::to_bytes(&captured)
                .is_ok_and(|next| click.compare_hand_entity(&held, &bucket, &before, &next))
        {
            return UseResult::Fail;
        }
    }
    model::forget(mob.id());
    mob.discard();
    host.effects.play_sound(
        click.world,
        view.position,
        "quark:item.bucket.fill_crab",
        SOUND_NEUTRAL,
        1.,
        1.,
    );
    host.mobs
        .award_advancement(player, "quark:content/crab_in_a_bucket", "crab_bucket");
    UseResult::Success
}

pub(crate) fn empty_bucket(click: &mut UseOnBlock<'_>) -> UseResult {
    let (Some(host), Some(content), Some(player), Ok(fluids)) = (
        HOST.get(),
        CONTENT.get(),
        click.player,
        fluid_world::require(),
    ) else {
        return UseResult::Fail;
    };
    if !player.may_build() || click.stack.count() != 1 {
        return UseResult::Fail;
    }
    let Some(Stack { components }) = click
        .stack
        .read()
        .and_then(|b| fastnbt::from_bytes(&b).ok())
    else {
        return UseResult::Fail;
    };
    if components
        .data
        .as_ref()
        .is_some_and(|data| !(0..6).contains(&data.variant))
    {
        return UseResult::Fail;
    }
    let world = click.world;
    let Some(cell) = fluids.inspect(world, click.position) else {
        return UseResult::Fail;
    };
    let (pos, cell) = if (cell.has_waterlogged_property && !cell.waterlogged)
        || (cell.liquid_block && cell.fluid.as_deref() == Some("minecraft:water"))
    {
        (click.position, cell)
    } else {
        let Some(pos) = adjacent(click.position, click.face) else {
            return UseResult::Fail;
        };
        let Some(cell) = fluids.inspect(world, pos) else {
            return UseResult::Fail;
        };
        (pos, cell)
    };
    let placed = if cell.has_waterlogged_property && !cell.waterlogged {
        content
            .describe_state(cell.state)
            .and_then(|id| content.state(&id.replace("waterlogged=false", "waterlogged=true")))
    } else if is_air(cell.state)
        || (cell.liquid_block && cell.fluid.as_deref() == Some("minecraft:water"))
    {
        content.state("minecraft:water[level=0]")
    } else {
        None
    };
    let Some(water) = placed else {
        return UseResult::Fail;
    };
    let evaporates = fluids.water_evaporates(world, pos);
    let change = |expected, state| {
        evaporates
            || expected == state
            || world.compare_transition(
                BlockUpdate {
                    position: pos,
                    state,
                    flags: abi::UPDATE_ALL,
                },
                expected,
                None,
            )
    };
    if !change(cell.state, water) {
        return UseResult::Fail;
    }
    let at = [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y),
        f64::from(pos.z) + 0.5,
    ];
    let Some(id) = host
        .mobs
        .spawn_with_reason(world, ID, at, vanilla_spawn_reason::BUCKET)
    else {
        change(water, cell.state);
        return UseResult::Fail;
    };
    let released = host.entities.with_entity(world, id, |mob| {
        let Some(mut state) = State::read(host, mob) else {
            return false;
        };
        if let Some(data) = components.data {
            state.variant = data.variant;
            state.no_spike = data.no_spike;
        }
        if let Some(name) = components.name
            && !serde_json::to_string(&name)
                .is_ok_and(|text| mob.set_custom_name(&text) == Some(true))
        {
            return false;
        }
        state.from_bucket = true;
        if !state.save(host, mob) {
            return false;
        }
        state.show(host, world, mob);
        true
    }) == Some(true);
    if !released
        || (!click.creative
            && !fastnbt::to_bytes(&fastnbt::nbt!({"id":"minecraft:bucket","count":1}))
                .is_ok_and(|item| click.stack.write(&item)))
    {
        host.entities.with_entity(world, id, |mob| mob.discard());
        change(water, cell.state);
        return UseResult::Fail;
    }
    if evaporates {
        host.effects.play_sound(
            world,
            at,
            "minecraft:block.fire.extinguish",
            SOUND_NEUTRAL,
            0.5,
            2.6,
        );
        host.effects
            .particles(world, "minecraft:large_smoke", at, [0.3; 3], 0., 8);
    } else {
        fluids.schedule_default_tick(world, pos, "minecraft:water");
        host.effects
            .emit_game_event(world, "minecraft:fluid_place", at, Some(player.id()));
    }
    host.effects.play_sound(
        world,
        at,
        "quark:item.bucket.empty_crab",
        SOUND_NEUTRAL,
        1.,
        1.,
    );
    host.effects
        .emit_game_event(world, "minecraft:entity_place", at, Some(player.id()));
    UseResult::Consume
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bucket_keeps_color_spikes_and_name_without_copying_world_state() {
        let state = State {
            variant: 5,
            no_spike: true,
            from_bucket: true,
            lightning_cooldown: 92,
            ..State::default()
        };
        let bytes = filled(state, Some(Value::String("Kelpie".into()))).unwrap();
        let stack: Stack = fastnbt::from_bytes(&bytes).unwrap();
        let data = stack.components.data.unwrap();
        assert_eq!(data.variant, 5);
        assert!(data.no_spike);
        assert_eq!(stack.components.name, Some(Value::String("Kelpie".into())));
        assert!(!bytes.windows(17).any(|w| w == b"LightningCooldown"));
    }
}
