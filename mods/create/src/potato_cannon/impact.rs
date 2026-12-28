//! Impact behavior shared by the vanilla crops and the datapack-defined ammunition.

use fastnbt::Value;
use moddedmc_api::{
    Pos,
    abi::{EntityChange, SET_MOTION},
    content::{self, BlockUpdate},
    effects::{ParticleOption, SOUND_NEUTRAL, SOUND_PLAYERS},
    entities::Entity,
    mobs::Mobs,
    native_entity::Event,
    services::create_potato_cannon,
};

use crate::{CONTENT, EFFECTS, ENTITIES, STACKS, entities::ENTITY_ALIVE, offset, states};

use super::{
    MONSTERS,
    projectile::{Flight, other_projectile},
    projectile_type::{BlockHit, BuiltInBlockHit, Effect, EntityHit, ProjectileType},
};

const DAMAGE_TYPE: &str = crate::release_damage_keys::POTATO_CANNON;

pub(super) fn pop(event: &Event<'_>, item: &Value, position: [f64; 3]) {
    if let Some(effects) = EFFECTS.get() {
        effects.play_sound(
            event.world,
            position,
            "create:potato_hit",
            SOUND_NEUTRAL,
            1.0,
            1.0,
        );
        if let Some(id) = crate::processing_recipes::item_id(item) {
            effects.particles_with_options(
                event.world,
                "minecraft:item",
                position,
                [0.25; 3],
                0.25,
                7,
                ParticleOption::Item(id),
                None,
            );
        }
    }
}

pub(super) fn drop_stack(event: &Event<'_>, stack: &Value, position: [f64; 3]) {
    if let (Some(stacks), Ok(bytes)) = (STACKS.get(), fastnbt::to_bytes(stack)) {
        stacks.spawn(event.world, position, [0.0; 3], &bytes);
    }
}

pub(super) fn recovery(event: &Event<'_>, shot: &Flight, ty: &ProjectileType, position: [f64; 3]) {
    if shot.recovery_chance > 0.0 && super::fire::random_float() <= shot.recovery_chance {
        drop_stack(event, &shot.item, position);
    } else if let Some(item) = ty
        .drop_stack
        .as_ref()
        .and_then(super::projectile_type::DropStack::item)
    {
        drop_stack(event, &item, position);
    }
}

pub(super) fn block_contact(
    mobs: Mobs,
    event: &Event<'_>,
    shot: &Flight,
    ty: &ProjectileType,
    position: [f64; 3],
    block_face: Option<(Pos, u8)>,
) {
    pop(event, &shot.item, position);
    if !block_face.is_some_and(|(pos, face)| match ty.on_block_hit.as_ref() {
        Some(BlockHit::BuiltIn(action)) => {
            place_on_contact(mobs, event, action, pos, face, position)
        }
        Some(BlockHit::AddOn { id }) => {
            create_potato_cannon::for_action(id).is_some_and(|action| {
                fastnbt::to_bytes(&shot.item)
                    .is_ok_and(|item| action.hit(event.world, pos, face, &item))
            })
        }
        None => false,
    }) {
        recovery(event, shot, ty, position);
    }
}

fn place_on_contact(
    mobs: Mobs,
    event: &Event<'_>,
    action: &BuiltInBlockHit,
    pos: Pos,
    face: u8,
    hit: [f64; 3],
) -> bool {
    let Some(&normal) = crate::FACES.get(usize::from(face)) else {
        return false;
    };
    let upward = normal[1] == 1;
    let is_crop = matches!(action, BuiltInBlockHit::PlantCrop { .. });
    if is_crop && !upward {
        return false;
    }
    let destination = offset(pos, normal);
    let mut current = [content::UNLOADED_STATE];
    if !event.world.read(&[destination], &mut current) {
        return true;
    }
    if !states().is_some_and(|states| states.replaceable.contains(&current[0])) {
        return false;
    }
    let block = match action {
        BuiltInBlockHit::PlantCrop { block } | BuiltInBlockHit::PlaceBlockOnGround { block } => {
            block
        }
    };
    let Some(state) = CONTENT.get().and_then(|content| content.state(block)) else {
        return false;
    };
    if is_crop && event.world.can_survive(destination, state) != Some(true) {
        return true;
    }
    if upward {
        return event.world.write(&[BlockUpdate {
            position: destination,
            state,
            flags: content::UPDATE_ALL,
        }]) == 1;
    }

    let mut neighbors = [content::UNLOADED_STATE; 2];
    event.world.read(
        &[
            offset(destination, [0, 1, 0]),
            offset(destination, [0, -1, 0]),
        ],
        &mut neighbors,
    );
    let is_air = |state| {
        CONTENT
            .get()
            .and_then(|content| content.describe_state(state))
            .is_some_and(|name| {
                matches!(
                    name.as_str(),
                    "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
                )
            })
    };
    let base_y = f64::from(destination.y);
    let mut y = hit[1] - 0.5;
    if !is_air(neighbors[0]) {
        y = y.min(base_y);
    }
    if !is_air(neighbors[1]) {
        y = y.max(base_y);
    }
    mobs.spawn_falling_block(
        event.world,
        [
            f64::from(destination.x) + 0.5,
            y,
            f64::from(destination.z) + 0.5,
        ],
        state,
    )
    .is_some()
}

fn apply_effect(mobs: Mobs, target: Entity<'_>, effect: &Effect) {
    if !mobs.apply_instant_effect(target, &effect.id, effect.duration as u8)
        && let Some(effects) = EFFECTS.get()
    {
        effects.add_effect_with_flags(
            target,
            &effect.id,
            effect.duration,
            effect.amplifier,
            effect.ambient,
            effect.show_particles,
            effect.show_icon.unwrap_or(effect.show_particles),
        );
    }
}

fn chorus_teleport(event: &Event<'_>, mobs: Mobs, target: Entity<'_>, diameter: f64) -> bool {
    let y_bound = diameter as u32;
    if !diameter.is_finite() || y_bound == 0 {
        return false;
    }
    let Some([x, y, z]) = target.view().map(|view| view.position) else {
        return false;
    };
    for _ in 0..16 {
        let destination = [
            x + (f64::from(super::fire::random_float()) - 0.5) * diameter,
            y + f64::from(crate::belt_inventory::next_int(y_bound)) - (diameter * 0.5).trunc(),
            z + (f64::from(super::fire::random_float()) - 0.5) * diameter,
        ];
        if !mobs.try_random_teleport(target, destination, true) {
            continue;
        }
        target.stop_riding();
        target.change(&EntityChange {
            mask: SET_MOTION,
            motion: [0.0; 3],
            ..EntityChange::default()
        });
        if let Some(effects) = EFFECTS.get() {
            let sound = if target.type_id() == "fox" {
                "minecraft:entity.fox.teleport"
            } else {
                "minecraft:item.chorus_fruit.teleport"
            };
            effects.play_sound(event.world, [x, y, z], sound, SOUND_PLAYERS, 1.0, 1.0);
            if let Some(view) = target.view() {
                effects.play_sound(event.world, view.position, sound, SOUND_NEUTRAL, 1.0, 1.0);
            }
        }
        return true;
    }
    false
}

fn cure_or_feed(mobs: Mobs, target: Entity<'_>) -> bool {
    // Create's conversion is initiated by its fixed Converter profile.
    const CONVERTER: [u8; 16] = 0xbe12d3dc_27d3_4992_8c97_66be53fd49c5_u128.to_be_bytes();
    if !mobs.try_cure_zombie_villager(
        target,
        CONVERTER,
        3600 + crate::belt_inventory::next_int(2401),
    ) {
        target.add_effect("minecraft:regeneration", 100, 1, false, true);
        target.add_effect("minecraft:absorption", 2400, 0, false, true);
    }
    true
}

fn entity_action(
    event: &Event<'_>,
    mobs: Mobs,
    target: Entity<'_>,
    item: &Value,
    action: &EntityHit,
) -> bool {
    match action {
        EntityHit::SetOnFire { ticks } => {
            mobs.set_on_fire(target, *ticks);
            false
        }
        EntityHit::PotionEffect {
            effect,
            level,
            ticks,
            recoverable,
        } => {
            if let (Some(amplifier), Ok(duration)) = (
                level
                    .checked_sub(1)
                    .and_then(|level| u8::try_from(level).ok()),
                i32::try_from(*ticks),
            ) && !mobs.apply_instant_effect(target, effect, duration as u8)
            {
                target.add_effect(effect, duration, amplifier, false, true);
            }
            !recoverable
        }
        EntityHit::FoodEffects {
            food_property,
            recoverable,
        } => {
            for possible in &food_property.effects {
                if super::fire::random_float() < possible.probability {
                    apply_effect(mobs, target, &possible.effect);
                }
            }
            !recoverable
        }
        EntityHit::SuspiciousStew => {
            let Value::Compound(stack) = item else {
                return false;
            };
            let Some(Value::Compound(parts)) = stack.get("components") else {
                return false;
            };
            let Some(Value::List(effects)) = parts.get("minecraft:suspicious_stew_effects") else {
                return false;
            };
            for effect in effects {
                let Value::Compound(effect) = effect else {
                    continue;
                };
                if let (Some(Value::String(id)), Some(Value::Int(duration))) =
                    (effect.get("id"), effect.get("duration"))
                {
                    target.add_effect(id, *duration, 0, false, true);
                }
            }
            false
        }
        EntityHit::ChorusTeleport { teleport_diameter } => {
            chorus_teleport(event, mobs, target, *teleport_diameter)
        }
        EntityHit::CureZombieVillager => cure_or_feed(mobs, target),
    }
}

pub(super) fn entity_contact(
    event: &Event<'_>,
    mobs: Mobs,
    shot: &mut Flight,
    ty: &ProjectileType,
    target_id: i32,
    hit: [f64; 3],
) -> bool {
    let Some(entities) = ENTITIES.get() else {
        return false;
    };
    entities
        .with_entity(event.world, target_id, |target| {
            if let Some(other) = other_projectile(target) {
                if shot.projectile_type != other.projectile_type {
                    for owner in [shot.owner, other.owner] {
                        crate::advancements::award(
                            event.world,
                            owner,
                            "create:potato_cannon_collide",
                        );
                    }
                }
                pop(event, &shot.item, hit);
                if let Some(view) = target.view() {
                    pop(event, &other.item, view.position);
                }
                target.discard();
                return false;
            }
            if target.flags() & ENTITY_ALIVE == 0 {
                return true;
            }
            pop(event, &shot.item, hit);
            if target.type_id() == "wither"
                && mobs
                    .health(target)
                    .is_some_and(|(health, max)| health <= max * 0.5)
            {
                return true;
            }
            if ty
                .pre_entity_hit
                .as_ref()
                .is_some_and(|action| entity_action(event, mobs, target, &shot.item, action))
            {
                return true;
            }
            let damage = ty.damage as f32;
            let owner = mobs.by_uuid(event.world, &shot.owner);
            let accepted = owner
                .and_then(|id| {
                    entities
                        .with_entity(event.world, id, |player| {
                            mobs.hurt_from(target, event.actor.entity, player, DAMAGE_TYPE, damage)
                        })
                        .flatten()
                })
                .unwrap_or_else(|| target.hurt(DAMAGE_TYPE, damage));
            if !accepted {
                return false;
            }
            if target.type_id() == "enderman" {
                return true;
            }
            if !ty
                .on_entity_hit
                .as_ref()
                .is_some_and(|action| entity_action(event, mobs, target, &shot.item, action))
            {
                recovery(event, shot, ty, hit);
            }
            let [x, _, z] = shot.motion;
            mobs.projectile_knockback(
                target,
                f64::from(ty.knockback) * 0.6,
                [x, z],
                (ty.reload_ticks < 10).then_some(ty.reload_ticks.saturating_add(10)),
            );
            let alive = target.flags() & ENTITY_ALIVE != 0;
            let defeated_monster = !alive
                && MONSTERS
                    .get()
                    .is_some_and(|category| category.contains(target));
            let hit_other_player = target.as_player().is_some() && owner != Some(target_id);
            if defeated_monster || hit_other_player {
                crate::advancements::award(event.world, shot.owner, "create:potato_cannon");
            }
            ty.sticky && alive && shot.stick(mobs, target, hit).is_some()
        })
        .unwrap_or(false)
}
