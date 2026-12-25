use fastnbt::ByteArray;
use moddedmc_api::{
    content::{Difficulty, World},
    entities::{ENTITY_ALIVE, Entity},
    interaction::{UseMob, UseResult, require_mob_hand_transaction},
    native_entity::PayloadEdit,
    player_transactions::StackEdit,
    stacks,
};

use super::{FOXHOUND, FOXHOUNDS, Host, SOUND_NEUTRAL, State, model, resists, shared, tame};
use crate::{change_count, item_id, oddities::tiny_potato};

pub(in crate::mob_catalogue) fn interact(
    host: &Host,
    click: &mut UseMob<'_>,
    mob: Entity<'_>,
) -> UseResult {
    let Some(player) = click.player.filter(|_| mob.flags() & ENTITY_ALIVE != 0) else {
        return UseResult::Pass;
    };
    let fox = host.mobs.kind(mob) == Some(FOXHOUND);
    let Some(before) = host.mobs.state(mob) else {
        return UseResult::Fail;
    };
    let mut state = if before.is_empty() {
        State::new(host, click.world, mob, fox)
    } else if let Some(state) = State::decode(host, mob, &before) {
        state
    } else {
        return UseResult::Fail;
    };
    let Some(held) = click
        .stack
        .read()
        .or_else(|| (click.stack.count() == 0).then(Vec::new))
    else {
        return UseResult::Fail;
    };
    let id = item_id(&held).unwrap_or_default();
    let Some(owner) = host.mobs.pet_owner(mob) else {
        return try_tame(host, click, mob, player, &mut state, &id, fox);
    };
    let world = click.world;
    if click.sneaking
        && (!fox || FOXHOUNDS.get().is_some_and(|cfg| cfg.pettable))
        && (if click.main_hand {
            held.is_empty()
        } else {
            host.equipment.living_held_item(player, true).is_none()
        })
    {
        if click.main_hand
            && world
                .game_time()
                .is_some_and(|time| time.saturating_sub(state.last_pet) > 20)
        {
            state.last_pet = world.game_time().unwrap_or_default();
            if !state.save(host, mob) {
                return UseResult::Fail;
            }
            affection(host, world, mob, fox);
            if fox
                && !click.creative
                && !resists(host, player)
                && player.water_contact().is_some_and(|(water, ..)| !water)
            {
                host.mobs.set_on_fire(player, 20);
            }
        }
        return UseResult::Consume;
    }
    let owned = host.mobs.uuid(player) == Some(owner);
    if !fox && let Some(mouth) = state.mouth() {
        state.mouth_item = None;
        if !exchange(click, &held, &held, &before, &state, Some(&mouth)) {
            return UseResult::Fail;
        }
        affection(host, world, mob, false);
        return UseResult::Consume;
    }
    if fox && id == tiny_potato::ID && state.potato_timer <= 0 {
        state.potato_timer = 600;
        if !consume(click, &held, &before, &state) {
            return UseResult::Fail;
        }
        if let Some(v) = mob.view() {
            host.effects.play_sound(
                world,
                v.position,
                "quark:entity.foxhound.eat",
                SOUND_NEUTRAL,
                1.,
                1.,
            );
        }
        return UseResult::Success;
    }

    let food = if fox {
        "minecraft:wolf_food"
    } else {
        "minecraft:meat"
    };
    if !held.is_empty()
        && host.tags.contains("item", food, &id)
        && let Some(info) = stacks::require_inspection()
            .ok()
            .and_then(|s| s.food(&held))
    {
        if host.mobs.health(mob).is_some_and(|(hp, max)| hp < max) {
            if !click.creative {
                click.stack.shrink(1);
            }
            host.mobs.heal(mob, info.nutrition as f32);
            if fox {
                super::wake(host, mob);
            }
            return UseResult::Consume;
        }
        if !(fox && state.sitting) && host.mobs.feed_breeding(mob, player, &mut click.stack) {
            if fox {
                super::wake(host, mob);
            }
            return UseResult::Success;
        }
    }
    if (!fox || owned)
        && let Some(color) = dye(&id)
        && color != state.collar_color
    {
        state.collar_color = color;
        if fox {
            state.wake();
        }
        if !consume(click, &held, &before, &state) {
            return UseResult::Fail;
        }
        model::show(host, world, mob, &state, fox);
        return UseResult::Consume;
    }
    if !fox && !held.is_empty() && host.tags.contains("item", "quark:shiba_holdables", &id) {
        let Ok(count) = i32::try_from(click.stack.count()) else {
            return UseResult::Fail;
        };
        let (Some(item), Some(remaining)) =
            (change_count(&held, 1 - count), change_count(&held, -1))
        else {
            return UseResult::Fail;
        };
        // Quark transfers one real item even when a Creative player offers it.
        state.mouth_item = Some(ByteArray::new(item.into_iter().map(|b| b as i8).collect()));
        return if exchange(click, &held, &remaining, &before, &state, None) {
            UseResult::Consume
        } else {
            UseResult::Fail
        };
    }
    if !owned {
        return UseResult::Fail;
    }
    if fox
        && matches!(
            id.as_str(),
            "minecraft:wolf_armor" | "minecraft:shears" | "minecraft:armadillo_scute"
        )
    {
        // Foxhound.mobInteract delegates its inherited body equipment actions
        // to Wolf. Keep the wake-up without consuming the hand or turning the
        // click into Quark's ordinary sit toggle.
        state.wake();
        return if state.save(host, mob) {
            UseResult::Pass
        } else {
            UseResult::Fail
        };
    }
    state.sitting = !state.sitting;
    if fox {
        state.wake();
    }
    if !host.mobs.update_native_pet(mob, owner, state.sitting) || !state.save(host, mob) {
        return UseResult::Fail;
    }
    stop(host, world, mob);
    model::show(host, world, mob, &state, fox);
    UseResult::Consume
}

fn stop(host: &Host, world: World<'_>, mob: Entity<'_>) {
    host.ai.stop(mob);
    host.ai.set_target(world, mob, None);
}

pub(super) fn safe_to_feed(host: &Host, world: World<'_>, player: Entity<'_>) -> bool {
    world.difficulty() == Some(Difficulty::Peaceful)
        || matches!(host.mobs.game_mode(player), Some(1 | 3))
        || host.effects.has_effect(player, super::FIRE_RESISTANCE) == Some(true)
}

fn try_tame(
    host: &Host,
    click: &mut UseMob<'_>,
    mob: Entity<'_>,
    player: Entity<'_>,
    state: &mut State,
    id: &str,
    fox: bool,
) -> UseResult {
    let world = click.world;
    let success = if fox && id == "minecraft:coal" && safe_to_feed(host, world, player) {
        FOXHOUNDS.get().is_some_and(|config| {
            world
                .random_double()
                .is_some_and(|r| r < config.tame_chance)
        })
    } else if !fox && id == "minecraft:bone" {
        mob.world_random_int(3) == Some(0)
    } else {
        // Passing a bone or food to the carrier would tame or breed an ordinary wolf.
        return if id == "minecraft:bone" || host.tags.contains("item", "minecraft:wolf_food", id) {
            UseResult::Fail
        } else {
            UseResult::Pass
        };
    };
    if success {
        let Some(owner) = host.mobs.uuid(player) else {
            return UseResult::Fail;
        };
        state.last_pet = world.game_time().unwrap_or_default();
        state.sitting = true;
        if !tame(host, mob, owner, true, fox) || !state.save(host, mob) {
            return UseResult::Fail;
        }
        stop(host, world, mob);
        model::show(host, world, mob, state, fox);
        if fox {
            host.mobs
                .award_advancement(player, "quark:content/tame_foxhound", "tame_foxhound");
        }
    }
    if !click.creative {
        click.stack.shrink(1);
    }
    host.mobs.tame_effect(world, mob, success);
    UseResult::Consume
}

fn affection(host: &Host, world: World<'_>, mob: Entity<'_>, fox: bool) {
    let Some(view) = mob.view() else { return };
    let [x, y, z] = view.position;
    host.effects
        .particles(world, "minecraft:heart", [x, y + 0.5, z], [0.; 3], 0.1, 1);
    let (sound, volume) = if fox {
        ("minecraft:entity.wolf.whine", 1.)
    } else {
        ("quark:entity.shiba.whine", 0.6)
    };
    host.effects.play_sound(
        world,
        view.position,
        sound,
        SOUND_NEUTRAL,
        volume,
        0.5 + world.random_float().unwrap_or(0.) * 0.5,
    );
}

fn dye(id: &str) -> Option<u8> {
    let dye = id.strip_prefix("minecraft:")?.strip_suffix("_dye")?;
    shared::DYES
        .iter()
        .position(|&name| name == dye)
        .map(|i| i as u8)
}

fn consume(click: &UseMob<'_>, held: &[u8], before: &[u8], state: &State) -> bool {
    if click.creative {
        return exchange(click, held, held, before, state, None);
    }
    change_count(held, -1)
        .is_some_and(|remaining| exchange(click, held, &remaining, before, state, None))
}

fn exchange(
    click: &UseMob<'_>,
    held: &[u8],
    remaining: &[u8],
    before: &[u8],
    state: &State,
    credit: Option<&[u8]>,
) -> bool {
    let (Ok(tx), Ok(after)) = (require_mob_hand_transaction(), fastnbt::to_bytes(state)) else {
        return false;
    };
    tx.compare(
        click,
        StackEdit {
            expected: held,
            replacement: remaining,
        },
        PayloadEdit {
            expected: before,
            replacement: &after,
        },
        credit,
        0,
        None,
    )
}
