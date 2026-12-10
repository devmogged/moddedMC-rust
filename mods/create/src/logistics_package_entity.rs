//! Persistent package carriers. The host supplies a stock interaction hitbox;
//! the package itself is a transient item display recreated on chunk load.
use crate::{DISPLAYS, ENTITIES, STACKS, logistics_package as package, logistics_stock};
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{EntityChange, SET_MOTION},
    content::World,
    entities::{self, EntitiesExtension},
    interaction::{
        self, InteractionExtension, ItemUse, ItemUsePhase, ItemUseResult, UseMob, UseOnBlock,
        UseResult,
    },
    native_entity::{self, ActorKind, Actors, Event, Phase, Spawn},
};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock, PoisonError},
};

static ACTORS: OnceLock<Actors> = OnceLock::new();
static KIND: OnceLock<ActorKind> = OnceLock::new();
type Visuals = HashMap<(usize, i32), Option<i32>>;
static VISUALS: Mutex<Option<Visuals>> = Mutex::new(None);
pub(super) const CHARGE_TICKS: u16 = u16::MAX;
struct Charge {
    start: u64,
    main_hand: bool,
    item: Value,
    player: String,
}
type Charges = HashMap<(usize, i32), Charge>;
static CHARGES: Mutex<Option<Charges>> = Mutex::new(None);

#[derive(Clone, Serialize, Deserialize)]
struct Data {
    #[serde(rename = "Box", skip_serializing_if = "Option::is_none")]
    box_item: Option<Value>,
    #[serde(rename = "Launch", default, skip_serializing_if = "Option::is_none")]
    launch: Option<[f64; 3]>,
    #[serde(rename = "Spill", default, skip_serializing_if = "VecDeque::is_empty")]
    spill: VecDeque<Value>,
    // A spawn-egg stack is attempted only once, even if its remainder must
    // wait across several ticks or a restart before the item spawn succeeds.
    #[serde(rename = "SpillEggChecked", default, skip_serializing_if = "is_false")]
    spill_egg_checked: bool,
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde passes a reference"
)]
const fn is_false(value: &bool) -> bool {
    !*value
}

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let actors = native_entity::require()?;
    actors.require_empty_hand_prediction()?;
    let _ = ACTORS.set(actors);
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::WorldRandom)?;
    let interaction = interaction::require()?;
    interaction.require_extension(InteractionExtension::ActorUse)?;
    interaction.require_extension(InteractionExtension::HandEntityTransaction)?;
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let actors = ACTORS.get().ok_or(RegistrationError::InvalidDefinition)?;
    let _ = KIND.set(actors.register(registry, event)?);
    crate::INTERACTION
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .on_use_actor(registry, pickup)?;
    Ok(())
}

fn dimensions(id: &str) -> Option<(f32, f32)> {
    if !package::is_package(id) {
        return None;
    }
    let (w, h) = match id {
        "create:cardboard_package_12x12" => (12, 12),
        "create:cardboard_package_10x12" => (10, 12),
        "create:cardboard_package_10x8" => (10, 8),
        _ => (12, 10),
    };
    Some((w as f32 / 16., h as f32 / 16.))
}

fn placement_point(mut point: [f64; 3], face: u8, width: f32, height: f32) -> Option<[f64; 3]> {
    let radius = f64::from(width) * 0.5;
    match face {
        0 => point[1] -= f64::from(height) + 0.25,
        1 => {}
        2 => point[2] -= radius,
        3 => point[2] += radius,
        4 => point[0] -= radius,
        5 => point[0] += radius,
        _ => return None,
    }
    point.iter().all(|v| v.is_finite()).then_some(point)
}

fn occupied(world: World<'_>, point: [f64; 3], width: f32, height: f32) -> bool {
    let Some(entities) = ENTITIES.get() else {
        return true;
    };
    let r = f64::from(width) * 0.5;
    let min = [point[0] - r, point[1], point[2] - r];
    let max = [point[0] + r, point[1] + f64::from(height), point[2] + r];
    let candidates = entities.entities_in(world, min, max, 0);
    let visuals = VISUALS.lock().unwrap_or_else(PoisonError::into_inner);
    candidates.iter().any(|id| {
        visuals
            .as_ref()
            .is_some_and(|v| v.contains_key(&(world.id(), *id)))
    })
}

pub(crate) fn use_on_block(context: &mut UseOnBlock<'_>) -> UseResult {
    if context.sneaking {
        return package::open_on_block(context);
    }
    let Some(item) = context
        .stack
        .read()
        .and_then(|bytes| fastnbt::from_bytes::<Value>(&bytes).ok())
    else {
        return UseResult::Fail;
    };
    let Some((width, height)) = dimensions(context.item) else {
        return UseResult::Pass;
    };
    if crate::belt_inventory::count(&item) != 1 || package::contents(&item).is_none() {
        return UseResult::Fail;
    }
    let point = [
        f64::from(context.position.x) + f64::from(context.hit[0]),
        f64::from(context.position.y) + f64::from(context.hit[1]),
        f64::from(context.position.z) + f64::from(context.hit[2]),
    ];
    let Some(point) = placement_point(point, context.face, width, height) else {
        return UseResult::Fail;
    };
    if occupied(context.world, point, width, height) {
        return UseResult::Fail;
    }
    if !spawn(context.world, item, point, None) {
        return UseResult::Fail;
    }
    context.stack.shrink(1);
    UseResult::Success
}

fn spawn(world: World<'_>, item: Value, point: [f64; 3], launch: Option<[f64; 3]>) -> bool {
    let Some((width, height)) = crate::processing_recipes::item_id(&item).and_then(dimensions)
    else {
        return false;
    };
    let (Some(actors), Some(kind), Ok(data)) = (
        ACTORS.get(),
        KIND.get(),
        fastnbt::to_bytes(&Data {
            box_item: Some(item),
            launch,
            spill: VecDeque::new(),
            spill_egg_checked: false,
        }),
    ) else {
        return false;
    };
    let words = logistics_stock::uuid();
    let uuid = std::array::from_fn(|i| words[i / 4].to_be_bytes()[i % 4]);
    actors.spawn(
        &world,
        *kind,
        &Spawn {
            uuid,
            position: point,
            width,
            height,
            physics: true,
            data: &data,
        },
    )
}

fn velocity(ticks: u64) -> f64 {
    let charge = ticks.min(20) as f64 / 20.;
    ((charge * charge + charge * 2.) / 3.).min(1.)
}

pub(super) fn charge_use(context: &mut ItemUse<'_>) -> ItemUseResult {
    let Some(player) = context.player else {
        return ItemUseResult::Pass;
    };
    let Some(name) = player.as_player().map(|p| p.name().to_owned()) else {
        return ItemUseResult::Pass;
    };
    let Some(item) = context
        .stack
        .read()
        .and_then(|bytes| fastnbt::from_bytes::<Value>(&bytes).ok())
    else {
        return ItemUseResult::Pass;
    };
    if crate::belt_inventory::count(&item) != 1 || package::contents(&item).is_none() {
        return ItemUseResult::Pass;
    }
    let key = (context.world.id(), player.id());
    let now = moddedmc_api::tick_count();
    let mut charges = CHARGES.lock().unwrap_or_else(PoisonError::into_inner);
    let charges = charges.get_or_insert_with(HashMap::new);
    charges.retain(|_, value| now.saturating_sub(value.start) <= u64::from(CHARGE_TICKS) + 1);
    if context.phase == ItemUsePhase::Start {
        charges.insert(
            key,
            Charge {
                start: now,
                main_hand: context.main_hand,
                item,
                player: name,
            },
        );
        return ItemUseResult::Start(CHARGE_TICKS);
    }
    let Some(charge) = charges.remove(&key) else {
        return ItemUseResult::Handled;
    };
    if charge.item != item || charge.main_hand != context.main_hand || charge.player != name {
        return ItemUseResult::Handled;
    }
    let speed = velocity(now.saturating_sub(charge.start));
    if speed < 0.1 {
        return ItemUseResult::Handled;
    }
    let (Some(view), Some(body)) = (player.view(), player.body()) else {
        return ItemUseResult::Handled;
    };
    let (sin_yaw, cos_yaw) = f64::from(view.yaw).to_radians().sin_cos();
    let (sin_pitch, cos_pitch) = f64::from(view.pitch).to_radians().sin_cos();
    let motion = [
        -sin_yaw * cos_pitch * speed * 2.,
        -sin_pitch * speed * 2.,
        cos_yaw * cos_pitch * speed * 2.,
    ];
    let mut point = view.position;
    point[1] += (body.max[1] - body.min[1]) * 0.5;
    for i in 0..3 {
        point[i] += motion[i];
    }
    if spawn(context.world, item, point, Some(motion)) {
        if !context.creative {
            context.stack.shrink(1);
        }
        if let Some(effects) = crate::EFFECTS.get() {
            effects.play_sound(
                context.world,
                view.position,
                "minecraft:entity.snowball.throw",
                moddedmc_api::effects::SOUND_NEUTRAL,
                0.5,
                0.5,
            );
        }
    }
    ItemUseResult::Handled
}

fn remove_visual(event: &Event<'_>) {
    let key = (event.world.id(), event.actor.entity.id());
    let old = VISUALS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
        .and_then(|v| v.remove(&key))
        .flatten();
    if let (Some(displays), Some(id)) = (DISPLAYS.get(), old) {
        displays.remove(event.world, id);
    }
}

fn render(event: &Event<'_>, item: &Value, position: [f64; 3]) {
    let (Some(displays), Some((_, height)), Ok(bytes)) = (
        DISPLAYS.get(),
        crate::processing_recipes::item_id(item).and_then(dimensions),
        fastnbt::to_bytes(item),
    ) else {
        return;
    };
    let mut position = position;
    position[1] += f64::from(height) * 0.5;
    let mut display = crate::belt_inventory::item_display(position, 0, true);
    display.scale = 1.;
    let key = (event.world.id(), event.actor.entity.id());
    let mut visuals = VISUALS.lock().unwrap_or_else(PoisonError::into_inner);
    let current = visuals
        .get_or_insert_with(HashMap::new)
        .entry(key)
        .or_default();
    if !current.is_some_and(|id| displays.update(event.world, id, &display)) {
        *current = displays.spawn_item(event.world, &bytes, &display);
    }
}

fn pickup(context: &mut UseMob<'_>) -> UseResult {
    let (Some(actor), Some(actors)) = (context.mob, ACTORS.get()) else {
        return UseResult::Pass;
    };
    let Some(old) = actors.data(actor) else {
        return UseResult::Pass;
    };
    let Ok(data) = fastnbt::from_bytes::<Data>(&old) else {
        return UseResult::Pass;
    };
    let Some(item) = data.box_item.as_ref() else {
        return UseResult::Pass;
    };
    if !crate::processing_recipes::item_id(item).is_some_and(package::is_package)
        || !data.spill.is_empty()
        || context.stack.count() != 0
    {
        return UseResult::Pass;
    }
    let (Ok(stack), Ok(claimed)) = (
        fastnbt::to_bytes(item),
        fastnbt::to_bytes(&Data {
            box_item: None,
            launch: None,
            spill: VecDeque::new(),
            spill_egg_checked: false,
        }),
    ) else {
        return UseResult::Fail;
    };
    // Atomically move the sealed box from the actor to the actual empty clicked
    // hand. An interrupted removal leaves an empty actor, which tick discards.
    if !context.compare_hand_entity(&[], &stack, &old, &claimed) {
        return UseResult::Fail;
    }
    if let (Some(effects), Some(view)) = (crate::EFFECTS.get(), actor.view()) {
        let pitch = actor.world_random_int(1 << 24).unwrap_or(0) as f32 / (1 << 24) as f32;
        effects.play_sound(
            context.world,
            view.position.map(|value| value.floor() + 0.5),
            "minecraft:entity.item.pickup",
            moddedmc_api::effects::SOUND_PLAYERS,
            0.2,
            0.75 + pitch,
        );
    }
    actor.discard();
    UseResult::Success
}

pub(crate) fn actor_binding() -> Option<(Actors, ActorKind)> {
    Some((*ACTORS.get()?, *KIND.get()?))
}

fn event(event: Event<'_>) -> bool {
    let bytes = event.actor.data();
    if let Some(result) = bytes
        .as_deref()
        .and_then(|bytes| crate::potato_cannon::actor_event(&event, bytes))
    {
        return result;
    }
    if matches!(event.phase, Phase::Removed | Phase::Unloaded) {
        remove_visual(&event);
        return true;
    }
    let Some(bytes) = bytes else {
        return false;
    };
    let Ok(mut data) = fastnbt::from_bytes::<Data>(&bytes) else {
        return false;
    };
    if !data.spill.is_empty() {
        return event.phase == Phase::Tick && spill(&event, &mut data, &bytes);
    }
    let Some(item) = data.box_item.as_ref() else {
        event.actor.entity.discard();
        return true;
    };
    if event.phase == Phase::Loaded && !event.actor.enable_empty_hand_prediction() {
        return false;
    }
    let Some(view) = event.actor.entity.view() else {
        return false;
    };
    match event.phase {
        // All pickup goes through the hand-aware transaction callback above.
        Phase::Used => return false,
        Phase::Tick => {
            if inside_water(&event) {
                let Some(contents) = package::contents(item) else {
                    return false;
                };
                let Some(stacks) = STACKS.get() else {
                    return false;
                };
                // Validate every stack before surrendering the sealed box.
                if !contents.iter().all(|item| {
                    fastnbt::to_bytes(item)
                        .ok()
                        .and_then(|bytes| stacks.info(&bytes))
                        .is_some_and(|info| info.count > 0 && info.count <= info.max_count)
                }) {
                    return false;
                }
                let pending = contents.into_iter().cloned().collect();
                let mut next = Data {
                    box_item: None,
                    launch: None,
                    spill: pending,
                    spill_egg_checked: false,
                };
                let Ok(saved) = fastnbt::to_bytes(&next) else {
                    return false;
                };
                if !event.actor.set_data(&saved) {
                    return false;
                }
                destroy_effects(&event, item, view.position);
                remove_visual(&event);
                if next.spill.is_empty() {
                    event.actor.entity.discard();
                    return true;
                }
                return spill(&event, &mut next, &saved);
            }
            let initial = data.launch.take();
            if initial.is_some()
                && !fastnbt::to_bytes(&data).is_ok_and(|bytes| event.actor.set_data(&bytes))
            {
                return false;
            }
            let velocity = initial.unwrap_or(view.motion);
            let motion = [
                velocity[0] * 0.91,
                (velocity[1] - 0.08).max(-3.92),
                velocity[2] * 0.91,
            ];
            event.actor.entity.change(&EntityChange {
                mask: SET_MOTION,
                motion,
                ..EntityChange::default()
            });
            event.actor.entity.move_by(motion);
        }
        _ => {}
    }
    if let Some(view) = event.actor.entity.view() {
        render(&event, item, view.position);
    }
    true
}

fn destroy_effects(event: &Event<'_>, item: &Value, position: [f64; 3]) {
    let (Some(effects), Ok(stack)) = (crate::EFFECTS.get(), fastnbt::to_bytes(item)) else {
        return;
    };
    let _ = effects.play_sound(
        event.world,
        position.map(|coordinate| coordinate.floor() + 0.5),
        "create:package_pop",
        moddedmc_api::effects::SOUND_BLOCKS,
        1.,
        1.,
    );
    let Some(body) = event.actor.entity.body() else {
        return;
    };
    // PackageDestroyPacket uses one item particle at the bounding-box center
    // plus four times its random velocity, independently on each axis.
    let motion: [f64; 3] = std::array::from_fn(|_| {
        let roll = event
            .actor
            .entity
            .world_random_int(1 << 24)
            .unwrap_or(1 << 23);
        (f64::from(roll) / f64::from(1 << 24) - 0.5) * 0.25
    });
    let origin = std::array::from_fn(|i| (body.min[i] + body.max[i]) * 0.5 + motion[i] * 4.);
    let _ = effects.item_stack_particles(event.world, &stack, origin, motion, 1., 0, None);
}

fn inside_water(event: &Event<'_>) -> bool {
    let Some(body) = event.actor.entity.body() else {
        return false;
    };
    let min = body.min.map(|v| v.floor() as i32);
    let max = body.max.map(|v| (v - 1e-6).floor() as i32);
    for x in min[0]..=max[0] {
        for y in min[1]..=max[1] {
            for z in min[2]..=max[2] {
                if matches!(
                    event.world.fluid_id(Pos { x, y, z }).as_deref(),
                    Some("minecraft:water" | "minecraft:flowing_water")
                ) {
                    return true;
                }
            }
        }
    }
    false
}

/// The pending contents stay in the persistent actor until each exact stack
/// has been emitted. On spawn rejection restore the preimage and retry later.
/// This is serial compensation, not a durable entity/chunk transaction.
fn spill(event: &Event<'_>, data: &mut Data, before: &[u8]) -> bool {
    let (Some(stacks), Some(view)) = (STACKS.get(), event.actor.entity.view()) else {
        return false;
    };
    let Some(item) = data.spill.front() else {
        return false;
    };
    let Ok(bytes) = fastnbt::to_bytes(item) else {
        return false;
    };
    let mut rejected = None;
    if !data.spill_egg_checked {
        // The release attempts one creature spawn per original slot, not per
        // egg. Claim that one egg before invoking the host and preserve the
        // remainder as an ordinary drop. Rejected spawns keep the entire stack.
        let Some(claimed) = claim_spill_egg(data) else {
            return false;
        };
        let Ok(saved) = fastnbt::to_bytes(&claimed) else {
            return false;
        };
        if !event.actor.set_data(&saved) {
            return false;
        }
        let [x, y, z] = view.position.map(|coordinate| coordinate.floor() as i32);
        if package::spawn_egg(event.world, Pos { x, y, z }, &bytes) {
            if claimed.spill.is_empty() {
                event.actor.entity.discard();
            }
            return true;
        }
        data.spill_egg_checked = true;
        let Ok(saved) = fastnbt::to_bytes(data) else {
            let _ = event.actor.set_data(before);
            return false;
        };
        if !event.actor.set_data(&saved) {
            let _ = event.actor.set_data(before);
            return false;
        }
        rejected = Some(saved);
    }
    data.spill.pop_front();
    data.spill_egg_checked = false;
    let Ok(saved) = fastnbt::to_bytes(data) else {
        return false;
    };
    if !event.actor.set_data(&saved) {
        return false;
    }
    if stacks
        .spawn(event.world, view.position, [0.; 3], &bytes)
        .is_none()
    {
        let _ = event.actor.set_data(rejected.as_deref().unwrap_or(before));
        return false;
    }
    if data.spill.is_empty() {
        event.actor.entity.discard();
    }
    true
}

fn claim_spill_egg(data: &Data) -> Option<Data> {
    let mut claimed = data.clone();
    let first = claimed.spill.front_mut()?;
    let count = crate::belt_inventory::count(first);
    if count <= 0 {
        return None;
    }
    if count == 1 {
        claimed.spill.pop_front();
        claimed.spill_egg_checked = false;
    } else {
        *first = crate::belt_inventory::with_count(first, count - 1);
        claimed.spill_egg_checked = true;
    }
    Some(claimed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destruction_claims_one_egg_and_persists_remainder_as_drop() {
        let egg = fastnbt::nbt!({"id": "minecraft:pig_spawn_egg", "count": 2i32});
        let next_slot = fastnbt::nbt!({"id": "minecraft:zombie_spawn_egg", "count": 1i32});
        let data = Data {
            box_item: None,
            launch: None,
            spill: VecDeque::from([egg.clone(), next_slot.clone()]),
            spill_egg_checked: false,
        };
        let claimed = claim_spill_egg(&data).expect("first egg");
        assert_eq!(data.spill[0], egg);
        assert_eq!(claimed.spill[0], crate::belt_inventory::with_count(&egg, 1));
        assert!(claimed.spill_egg_checked);
        let bytes = fastnbt::to_bytes(&claimed).expect("save remainder");
        let mut restored: Data = fastnbt::from_bytes(&bytes).expect("load remainder");
        assert!(restored.spill_egg_checked);
        restored.spill.pop_front();
        restored.spill_egg_checked = false;
        assert_eq!(restored.spill, VecDeque::from([next_slot]));
        let last = claim_spill_egg(&restored).expect("last egg");
        assert!(last.spill.is_empty());
        assert!(!last.spill_egg_checked);
    }

    #[test]
    fn release_dimensions_and_face_offsets() {
        assert_eq!(
            dimensions("create:cardboard_package_10x8"),
            Some((0.625, 0.5))
        );
        assert_eq!(
            dimensions("create:rare_creeper_package"),
            Some((0.75, 0.625))
        );
        assert_eq!(dimensions("minecraft:paper"), None);
        assert_eq!(placement_point([1.; 3], 0, 0.75, 0.75), Some([1., 0., 1.]));
        assert_eq!(
            placement_point([1.; 3], 5, 0.75, 0.75),
            Some([1.375, 1., 1.])
        );
    }

    #[test]
    fn release_charge_curve_and_threshold() {
        assert_eq!(velocity(0), 0.);
        assert!(velocity(2) < 0.1);
        assert!(velocity(3) >= 0.1);
        assert_eq!(velocity(20), 1.);
        assert_eq!(velocity(100), 1.);
    }
}
