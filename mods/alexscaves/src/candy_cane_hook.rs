//! Candy Cane Hook 2.0.2: a checked held hook, actual collision, then one paid reel.
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};

use fastnbt::{IntArray, Value};
use moddedmc_api::{
    InterfaceUnavailable, Pos,
    abi::{
        ENTITY_ALIVE, ENTITY_NON_LIVING, ENTITY_SNEAKING, EntityChange, PLAYER_INPUT_SNEAK,
        SET_MOTION, SOUND_NEUTRAL,
    },
    content::{Content, World, WorldExtension},
    effects,
    entities::{self, EntitiesExtension, Entity},
    equipment, interaction,
    interaction::{ItemUse, ItemUseControl, ItemUseStagePhase},
    mobs,
    native_entity::{self, Event, Phase},
    projectile_world::{self, ProjectileFactory},
    stacks,
};
use serde::{Deserialize, Serialize};

// The release's Damage accessor is live only, and is not written into saved Hook NBT.
// Keep the single contact payment separate from the persisted custody payload.
type ContactKey = (&'static str, [u8; 16]);
static SHARP_CONTACT: LazyLock<Mutex<HashMap<ContactKey, f32>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) const ID: &str = "alexscaves:candy_cane_hook";
const LAST: &str = "LastLaunchedHookUUID";
const REEL: &str = "Reeling";
const LAUNCH_SOUND: &str = "alexscaves:candy_cane_hook_launch";
const REEL_SOUND: &str = "alexscaves:candy_cane_hook_reel";
type Nbt = HashMap<String, Value>;

pub(crate) struct Factory;

impl ProjectileFactory for Factory {
    fn default_payload(_: &str, _: [f64; 3]) -> Option<Vec<u8>> {
        None
    }
}

#[derive(Clone, Deserialize, PartialEq, Serialize)]
struct Hook {
    kind: String,
    owner: IntArray,
    main_hand: bool,
    motion: [f64; 3],
    anchor: Option<[f64; 3]>,
    target: Option<IntArray>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ridden: Option<IntArray>,
    reel: bool,
    flung: bool,
}

impl Hook {
    fn decode(bytes: &[u8]) -> Option<Self> {
        let hook: Self = fastnbt::from_bytes(bytes).ok()?;
        (hook.kind == ID).then_some(hook)
    }
}

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::ClipColliders)?;
    content.require_extension(WorldExtension::Raycast)?;
    content.require_extension(WorldExtension::Dimension)?;
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::Movement)?;
    entities.require_extension(EntitiesExtension::RidingQueries)?;
    interaction::require()?.require_extension(interaction::InteractionExtension::BlockUse)?;
    equipment::require()?.require_living_hands()?;
    native_entity::require()?.require_seats()?;
    mobs::require()?.require_extension(mobs::MobsExtension::ControlledProjectiles)?;
    stacks::require()?.require_damage()?;
    Ok(())
}

fn field_uuid(data: &Nbt, key: &str) -> Option<[u8; 16]> {
    match data.get(key)? {
        Value::IntArray(uuid) => crate::gum_worm::decode(uuid),
        _ => None,
    }
}

fn stack_data(stack: &Nbt) -> Option<&Nbt> {
    let Value::Compound(components) = stack.get("components")? else {
        return None;
    };
    let Value::Compound(data) = components.get("minecraft:custom_data")? else {
        return None;
    };
    Some(data)
}

fn set_hook_state(stack: &[u8], uuid: [u8; 16], reeling: bool) -> Option<Vec<u8>> {
    let mut stack: Nbt = fastnbt::from_bytes(stack).ok()?;
    let Value::Compound(components) = stack
        .entry("components".to_owned())
        .or_insert_with(|| Value::Compound(Nbt::new()))
    else {
        return None;
    };
    let Value::Compound(custom) = components
        .entry("minecraft:custom_data".to_owned())
        .or_insert_with(|| Value::Compound(Nbt::new()))
    else {
        return None;
    };
    custom.insert(
        LAST.to_owned(),
        Value::IntArray(crate::gum_worm::words(uuid)),
    );
    custom.insert(REEL.to_owned(), Value::Byte(i8::from(reeling)));
    fastnbt::to_bytes(&stack).ok()
}

fn active_owner(
    world: World<'_>,
    uuid: &[u8; 16],
    owner: [u8; 16],
    main: bool,
) -> Option<(i32, Hook)> {
    let id = mobs::require().ok()?.by_uuid(world, uuid)?;
    let actors = native_entity::require().ok()?;
    let hook = entities::require()
        .ok()?
        .with_entity(world, id, |entity| Hook::decode(&actors.data(entity)?))??;
    (crate::gum_worm::decode(&hook.owner) == Some(owner) && hook.main_hand == main)
        .then_some((id, hook))
}

pub(crate) fn attached_to(world: World<'_>, rider: Entity<'_>, head: [u8; 16], main: bool) -> bool {
    let use_hook = || {
        let rider_uuid = mobs::require().ok()?.uuid(rider)?;
        let raw = equipment::require().ok()?.living_held_stack(rider, main)?;
        let stack: Nbt = fastnbt::from_bytes(&raw).ok()?;
        if !matches!(stack.get("id"), Some(Value::String(id)) if id == ID) {
            return None;
        }
        let linked = field_uuid(stack_data(&stack)?, LAST)?;
        let (_, hook) = active_owner(world, &linked, rider_uuid, main)?;
        Some(!hook.reel && hook.target.as_ref().and_then(crate::gum_worm::decode) == Some(head))
    };
    use_hook().unwrap_or(false)
}

fn play(world: World<'_>, pos: [f64; 3], id: &str) {
    if let Ok(api) = effects::require() {
        let pitch = world
            .random_float()
            .map_or(0.4, |draw| 0.4 / (draw * 0.4 + 0.8));
        api.play_sound(world, pos, id, SOUND_NEUTRAL, 0.5, pitch);
    }
}

fn toward(from: [f64; 3], to: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| to[i] - from[i])
}

fn length(v: [f64; 3]) -> f64 {
    v.into_iter().map(|x| x * x).sum::<f64>().sqrt()
}

fn sharp_damage(stack: &[u8]) -> f32 {
    crate::weapon_enchantments::level_in_archive(stack, "alexscaves:sharp_cane")
        .clamp(0, 2) as f32
        * 3.0
}

fn sharp_contact(key: ContactKey) -> Option<f32> {
    SHARP_CONTACT
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&key)
}

fn launch(
    ctx: &mut ItemUse<'_, ItemUseStagePhase>,
    owner: Entity<'_>,
    owner_uuid: [u8; 16],
) -> Option<()> {
    let world = ctx.world;
    let view = owner.view()?;
    let (sin, cos) = f64::from(view.yaw).to_radians().sin_cos();
    let right = owner.is_right_handed().unwrap_or(true) == ctx.main_hand;
    let lateral = if right { -0.45 } else { 0.45 };
    let position = [
        view.position[0] - sin * 0.95 + lateral * cos,
        view.position[1] + owner.eye_height()?,
        view.position[2] + cos * 0.95 + lateral * sin,
    ];
    let direction = [
        -sin,
        -f64::from(view.pitch).to_radians().tan().clamp(-5., 5.),
        cos,
    ];
    let speed = 0.5 / length(direction) + 0.5;
    let hook = Hook {
        kind: ID.to_owned(),
        owner: crate::gum_worm::words(owner_uuid),
        main_hand: ctx.main_hand,
        motion: direction.map(|v| v * speed),
        anchor: None,
        target: None,
        ridden: None,
        reel: false,
        flung: false,
    };
    let uuid = crate::abyssal_waves::new_uuid(world)?;
    let bytes = fastnbt::to_bytes(&hook).ok()?;
    let before = ctx.stack.read()?;
    let sharp = sharp_damage(&before);
    let sharp_key = if sharp > 0.0 {
        Some((world.dimension_id()?, uuid))
    } else {
        None
    };
    let after = set_hook_state(&before, uuid, false)?;
    let actor = projectile_world::require_named().ok()?;
    if !ctx.stack.write(&after) {
        return None;
    }
    // Attach the live enchantment before publishing the actor, so even its
    // first ordinary tick sees the captured stack level. A rejected spawn
    // cannot leave a live payment entry behind.
    if let Some(key) = sharp_key {
        let inserted = {
            let mut contacts = SHARP_CONTACT
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if let std::collections::hash_map::Entry::Vacant(entry) = contacts.entry(key) {
                entry.insert(sharp);
                true
            } else {
                false
            }
        };
        if !inserted {
            ctx.stack.write(&before);
            return None;
        }
    }
    if !actor.spawn(world, ID, uuid, position, &bytes) {
        if let Some(key) = sharp_key {
            let _ = sharp_contact(key);
        }
        ctx.stack.write(&before);
        return None;
    }
    play(world, view.position, LAUNCH_SOUND);
    Some(())
}

fn reel(
    world: World<'_>,
    stack: &mut interaction::Stack<'_>,
    creative: bool,
    id: i32,
    mut hook: Hook,
    uuid: [u8; 16],
) -> Option<()> {
    if hook.reel {
        return None;
    }
    let before = stack.read()?;
    let mut after = set_hook_state(&before, uuid, true)?;
    if !creative {
        after = stacks::require().ok()?.damage(&after, 1)?;
    }
    hook.reel = true;
    let new = fastnbt::to_bytes(&hook).ok()?;
    let actors = native_entity::require().ok()?;
    if !stack.write(&after) {
        return None;
    }
    if entities::require()
        .ok()?
        .with_entity(world, id, |actor| actors.set_data(actor, &new))
        != Some(true)
    {
        stack.write(&before);
        return None;
    }
    Some(())
}

pub(crate) fn use_item(ctx: &mut ItemUse<'_, ItemUseStagePhase>) -> ItemUseControl {
    if ctx.phase != ItemUseStagePhase::Start {
        return ItemUseControl::Pass;
    }
    let mut changed = || {
        let owner = ctx.player?;
        let uuid = mobs::require().ok()?.uuid(owner)?;
        let stack: Nbt = fastnbt::from_bytes(&ctx.stack.read()?).ok()?;
        let other = ctx
            .other_hand
            .read()
            .and_then(|raw| fastnbt::from_bytes::<Nbt>(&raw).ok());
        let other = other
            .as_ref()
            .filter(|data| matches!(data.get("id"), Some(Value::String(id)) if id == ID));
        let other_hook = other.is_some();
        let other_active = other
            .and_then(stack_data)
            .and_then(|marks| field_uuid(marks, LAST))
            .and_then(|other_uuid| {
                let (id, hook) = active_owner(ctx.world, &other_uuid, uuid, !ctx.main_hand)?;
                Some((id, hook, other_uuid))
            });
        if let Some((linked, (id, hook))) = stack_data(&stack)
            .and_then(|marks| field_uuid(marks, LAST))
            .and_then(|linked| {
                Some((
                    linked,
                    active_owner(ctx.world, &linked, uuid, ctx.main_hand)?,
                ))
            })
        {
            // The other unused hook must be launched first.
            if (other_hook && other_active.is_none()) || riding_link(ctx.world, owner, &hook) {
                return None;
            }
            if let Some((other_id, other, other_uuid)) = other_active {
                let _ = reel(
                    ctx.world,
                    &mut ctx.other_hand,
                    ctx.creative,
                    other_id,
                    other,
                    other_uuid,
                );
            }
            reel(ctx.world, &mut ctx.stack, ctx.creative, id, hook, linked)?;
            play(ctx.world, owner.view()?.position, REEL_SOUND);
            Some(())
        } else if ctx.main_hand || other_active.is_some() {
            launch(ctx, owner, uuid)
        } else {
            None
        }
    };
    if changed().is_some() {
        ItemUseControl::Handled
    } else {
        ItemUseControl::Pass
    }
}

fn velocity(entity: Entity<'_>, motion: [f64; 3]) {
    entity.change(&EntityChange {
        mask: SET_MOTION,
        motion,
        ..Default::default()
    });
}

fn riding_link(world: World<'_>, owner: Entity<'_>, hook: &Hook) -> bool {
    hook.ridden
        .as_ref()
        .and_then(crate::gum_worm::decode)
        .and_then(|uuid| mobs::require().ok()?.by_uuid(world, &uuid))
        .is_some_and(|vehicle| owner.vehicle() == Some(vehicle))
}

fn fly(
    world: World<'_>,
    actor: Entity<'_>,
    owner: Entity<'_>,
    key: Option<ContactKey>,
    hook: &mut Hook,
    at: [f64; 3],
) -> Option<()> {
    let next = std::array::from_fn(|i| at[i] + hook.motion[i]);
    world.block_state(Pos::from_coords(next))?;
    let target = world
        .raycast(at, next, Some(actor.id()))
        .and_then(|(_, hit)| hit)
        .filter(|hit| *hit != owner.id())
        .and_then(|hit| {
            entities::require()
                .ok()?
                .with_entity(world, hit, |victim| {
                    if victim.id() == actor.id()
                        || victim.flags() & ENTITY_ALIVE == 0
                        || mobs::require().ok()?.kind(victim) == Some(ID)
                    {
                        return None;
                    }
                    let head = crate::gum_worm::hooked_head(world, victim);
                    let uuid = head.or_else(|| mobs::require().ok()?.uuid(victim))?;
                    Some((uuid, victim.view()?.position, victim.id(), head.is_none()))
                })?
        });
    if let Some((target, pos, direct, ordinary)) = target {
        hook.target = Some(crate::gum_worm::words(target));
        hook.anchor = Some(pos);
        actor.set_position(pos);
        // Contact is single-shot even if the native hit is rejected or the next
        // saved payload write fails. Mapped worm and mounted contact stay on
        // their previous path; only an actual ordinary living target is paid.
        if let Some(damage) = key.and_then(sharp_contact)
            && ordinary
            && let (Ok(actors), Ok(native)) = (entities::require(), mobs::require())
        {
            actors.with_entity(world, direct, |victim| {
                if native.uuid(victim) == Some(target)
                    && victim.flags() & (ENTITY_ALIVE | ENTITY_NON_LIVING) == ENTITY_ALIVE
                    && victim.vehicle().is_none()
                    && owner.as_player().is_some()
                    && owner.flags() & ENTITY_ALIVE != 0
                    && owner.vehicle().is_none()
                {
                    let _ = native.hurt_from(victim, actor, owner, "minecraft:thrown", damage);
                }
            });
        }
    } else {
        let clip = world.clip_colliders(at, next)?;
        actor.set_position(clip.location.0);
        if clip.hit {
            hook.anchor = Some(clip.location.0);
            hook.motion = [0.; 3];
        } else {
            hook.motion = hook.motion.map(|v| v * 0.9);
            hook.motion[1] -= f64::from(0.08_f32);
        }
    }
    Some(())
}

fn advance(event: &Event<'_>, owner: Entity<'_>, hook: &mut Hook) -> Option<()> {
    let actor = event.actor.entity;
    let at = actor.view()?.position;
    let owner_pose = owner.view()?;
    let own_hand = equipment::require()
        .ok()?
        .living_held_stack(owner, hook.main_hand)
        .and_then(|raw| fastnbt::from_bytes::<Nbt>(&raw).ok())
        .filter(|hand| hand.get("id") == Some(&Value::String(ID.to_owned())))
        .and_then(|hand| stack_data(&hand).and_then(|marks| field_uuid(marks, LAST)));
    // A mounted player's native shift input can arrive before the ordinary
    // sneaking pose changes on an Interaction carrier.
    let shifting = owner.flags() & ENTITY_SNEAKING != 0
        || mobs::require()
            .ok()?
            .player_input(owner)
            .is_some_and(|keys| keys & PLAYER_INPUT_SNEAK != 0);
    if shifting && riding_link(event.world, owner, hook) {
        owner.stop_riding();
    }
    if hook.ridden.is_some() && !riding_link(event.world, owner, hook)
        || shifting
        || own_hand != Some(event.actor.uuid)
    {
        hook.reel = true;
        hook.flung = true;
    }
    if hook.reel && actor.age()? > 5 {
        if !hook.flung {
            hook.flung = true;
            if own_hand == Some(event.actor.uuid)
                && let Some(anchor) = hook.anchor
            {
                if let Some(target) = hook.target.as_ref().and_then(crate::gum_worm::decode) {
                    if let Some(target) = mobs::require().ok()?.by_uuid(event.world, &target) {
                        entities::require()
                            .ok()?
                            .with_entity(event.world, target, |victim| {
                                if mobs::require().ok().and_then(|mobs| mobs.kind(victim))
                                    != Some(crate::gum_worm::ID)
                                    && let Some(view) = victim.view()
                                {
                                    let mut pull = toward(view.position, owner_pose.position)
                                        .map(|v| v * f64::from(0.2_f32));
                                    pull[1] += 0.2;
                                    velocity(
                                        victim,
                                        std::array::from_fn(|i| view.motion[i] + pull[i]),
                                    );
                                }
                            });
                    }
                } else {
                    let mut pull =
                        toward(owner_pose.position, anchor).map(|v| v * f64::from(0.2_f32));
                    pull[1] += 0.2;
                    velocity(
                        owner,
                        std::array::from_fn(|i| owner_pose.motion[i] + pull[i]),
                    );
                }
            }
        }
        let eyes = [
            owner_pose.position[0],
            owner_pose.position[1] + owner.eye_height()?,
            owner_pose.position[2],
        ];
        let step = toward(at, eyes);
        let distance = length(step);
        if distance < f64::from(0.85_f32) {
            actor.discard();
        } else {
            actor.set_position(std::array::from_fn(|i| at[i] + step[i] / distance.max(1.)));
        }
    } else if !hook.reel
        && let Some(target) = hook.target.as_ref().and_then(crate::gum_worm::decode)
    {
        let mobs = mobs::require().ok()?;
        let next = mobs.by_uuid(event.world, &target).and_then(|id| {
            entities::require()
                .ok()?
                .with_entity(event.world, id, |victim| {
                    if victim.flags() & ENTITY_ALIVE == 0 {
                        return None;
                    }
                    if mobs.kind(victim) == Some(crate::gum_worm::ID) {
                        return crate::gum_worm::with_riding_segment(
                            event.world,
                            victim,
                            |seat, at| {
                                let seat_uuid = mobs.uuid(seat)?;
                                let distance = toward(owner_pose.position, at);
                                let range = length(distance);
                                if owner.vehicle() == Some(seat.id()) {
                                    hook.ridden = Some(crate::gum_worm::words(seat_uuid));
                                } else if owner.vehicle().is_none()
                                    && seat.seat_occupant(0).is_none()
                                {
                                    if range < 4. {
                                        if owner.start_riding(seat.id(), false) {
                                            hook.ridden = Some(crate::gum_worm::words(seat_uuid));
                                        }
                                    } else {
                                        velocity(
                                            owner,
                                            std::array::from_fn(|i| {
                                                owner_pose.motion[i] * f64::from(0.8_f32)
                                                    + distance[i] / range.max(1.)
                                            }),
                                        );
                                    }
                                }
                                Some(at)
                            },
                        );
                    }
                    let mut position = victim.view()?.position;
                    let body = victim.body()?;
                    position[1] += (body.max[1] - body.min[1]) * 0.5;
                    Some(position)
                })?
        });
        if let Some(next) = next {
            hook.anchor = Some(next);
            actor.set_position(next);
        } else {
            hook.reel = true;
            hook.flung = true;
        }
    } else if !hook.reel && hook.anchor.is_none() {
        fly(
            event.world,
            actor,
            owner,
            event
                .world
                .dimension_id()
                .map(|dimension| (dimension, event.actor.uuid)),
            hook,
            at,
        )?;
    }
    Some(())
}

pub(crate) fn actor_event(event: &Event<'_>) -> bool {
    if matches!(event.phase, Phase::Unloaded | Phase::Removed)
        && let Some(dimension) = event.world.dimension_id()
    {
        let _ = sharp_contact((dimension, event.actor.uuid));
    }
    let Some(mut hook) = event.actor.data().and_then(|bytes| Hook::decode(&bytes)) else {
        return false;
    };
    let before = hook.clone();
    if event.phase == Phase::Tick
        && let Some(owner) = crate::gum_worm::decode(&hook.owner)
        && let Ok(mobs) = mobs::require()
        && let Some(id) = mobs.by_uuid(event.world, &owner)
        && let Ok(api) = entities::require()
        && api
            .with_entity(event.world, id, |owner| advance(event, owner, &mut hook))
            .flatten()
            .is_some()
        && hook != before
        && let Ok(data) = fastnbt::to_bytes(&hook)
    {
        event.actor.set_data(&data);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sharp_cane_uses_only_released_live_levels() {
        for (level, expected) in [(-1, 0.0), (0, 0.0), (1, 3.0), (2, 6.0), (3, 6.0)] {
            let archive = fastnbt::to_bytes(&fastnbt::nbt!({
                "id": ID,
                "count": 1_i32,
                "components": {"minecraft:enchantments":{"alexscaves:sharp_cane":level}},
            }))
            .expect("valid test stack");
            assert_eq!(sharp_damage(&archive), expected);
        }
        assert_eq!(sharp_damage(&[]), 0.0);
    }

    #[test]
    fn sharp_contact_can_be_consumed_only_once() {
        let key = ("minecraft:overworld", [42; 16]);
        SHARP_CONTACT
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key, 6.0);
        assert_eq!(sharp_contact(key), Some(6.0));
        assert_eq!(sharp_contact(key), None);
    }
}
