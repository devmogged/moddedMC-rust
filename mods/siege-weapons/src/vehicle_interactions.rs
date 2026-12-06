//! Exact-target held-stack interactions with live actor/slot compare-and-swap.
use super::*;
use fastnbt::Value;
use moddedmc_api::{
    interaction::{UseMob, UseResult},
    native_entity::PayloadEdit,
    player_transactions::SlotEdit,
};

struct PendingUse {
    player: [u8; 16],
    mounted: bool,
    selected_slot: u32,
    expected: Vec<u8>,
    replacement: Vec<u8>,
    slots: Vec<(u32, Vec<u8>, Vec<u8>)>,
    loaded: Option<WeaponKind>,
    name: Option<String>,
    repaired: bool,
}

static PENDING: OnceLock<Mutex<BTreeMap<[u8; 16], PendingUse>>> = OnceLock::new();

fn pending() -> &'static Mutex<BTreeMap<[u8; 16], PendingUse>> {
    PENDING.get_or_init(|| Mutex::new(BTreeMap::new()))
}

pub(super) fn cancel_pending(uuid: [u8; 16]) {
    pending()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .remove(&uuid);
}

pub(super) fn apply_pending(runtime: Runtime, world: World<'_>, actor: native_entity::Actor<'_>) {
    let Some(action) = pending()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .remove(&actor.uuid)
    else {
        return;
    };
    let Some(player_id) = runtime.apis.mobs.by_uuid(world, &action.player) else {
        return;
    };
    let Some(view) = actor.entity.view() else {
        return;
    };
    let edits: Vec<_> = action
        .slots
        .iter()
        .map(|(slot, before, after)| SlotEdit {
            slot: *slot,
            expected: before,
            replacement: after,
        })
        .collect();
    let applied = runtime
        .apis
        .entities
        .with_entity(world, player_id, |player| {
            if player.player_selected_slot() != Some(action.selected_slot)
                || (action.mounted
                    && (player.vehicle() != Some(actor.entity.id())
                        || actor.passenger_seat(player.id()) != Some(0)))
                || !player
                    .view()
                    .is_some_and(|p| squared_distance(p.position, view.position) <= 64.0)
            {
                return false;
            }
            runtime.apis.held_actor_transaction.compare(
                world,
                actor.entity,
                actor.uuid,
                player,
                &edits,
                PayloadEdit {
                    expected: &action.expected,
                    replacement: &action.replacement,
                },
            )
        })
        .unwrap_or(false);
    if !applied {
        runtime
            .apis
            .entities
            .with_entity(world, player_id, |player| {
                runtime.apis.mobs.message(
                    player,
                    "Vehicle or held items changed; interaction canceled.",
                    true,
                )
            });
        return;
    }
    if let Ok(ActorData::Machine(machine)) = serde_json::from_slice(&action.replacement)
        && !cache_machine(
            runtime,
            world,
            uuid_key(&actor.uuid),
            MachineRecord {
                dimension: world
                    .dimension_id()
                    .unwrap_or("minecraft:overworld")
                    .to_owned(),
                position: view.position,
                machine,
            },
            true,
        )
    {
        moddedmc_api::warn("siegeweapons: failed to refresh weapon index after interaction");
    }
    if let Some(kind) = action.loaded {
        let (sound, volume) = audio::loaded(kind);
        play_sound(runtime, world, view.position, sound, volume);
    }
    if let Some(name) = action.name {
        let _ = actor.entity.set_custom_name(&name);
    }
    if action.repaired {
        let [x, y, z] = view.position;
        for (height, sound) in [
            (1.0, "minecraft:block.wood.hit"),
            (2.0, "minecraft:block.wood.place"),
        ] {
            let _ = runtime.apis.effects.play_sound(
                world,
                [x, y + height, z],
                sound,
                moddedmc_api::abi::SOUND_BLOCKS,
                1.0,
                rand::random_range(0.9..1.1),
            );
        }
    }
}

fn machine_seat(kind: WeaponKind) -> [f64; 3] {
    match kind {
        WeaponKind::Catapult => [1.0, 0.0, -2.5],
        WeaponKind::Ballista => [0.0, 0.0, -f64::from(1.8_f32)],
    }
}

const TRANSPORT_SEATS: [[f64; 3]; 1] = [[0.0; 3]];
const HORSE_CART_SEATS: [[f64; 3]; 2] = [[0.0, 0.8, 1.8_f32 as f64], [0.0, 0.0, 3.1_f32 as f64]];
const HORSE_CART_DISMOUNTS: [[f64; 3]; 2] = [[-1.5, 0.0, 0.0], [1.5, 0.0, 0.0]];

/// The release aligns the rider's yaw and pitch when entering any vehicle.
pub(super) fn mount(
    actor: native_entity::Actor<'_>,
    rider: entities::Entity<'_>,
    seat: usize,
) -> bool {
    let Some(view) = actor.entity.view() else {
        return false;
    };
    if rider.flags() & ENTITY_ALIVE == 0 || !actor.mount_seat(rider, seat, false) {
        return false;
    }
    orient(rider, view.yaw);
    let _ = rider.set_pitch(view.pitch);
    true
}

pub(super) fn detach_horse(actor: native_entity::Actor<'_>, horse: entities::Entity<'_>) -> bool {
    let Some(view) = actor.entity.view() else {
        return false;
    };
    if horse.vehicle() != Some(actor.entity.id())
        || !horse.stop_riding()
        || horse.vehicle().is_some()
    {
        return false;
    }
    let _ = horse.equine_control(false, None);
    let _ = horse.change(&moddedmc_api::abi::EntityChange {
        mask: moddedmc_api::abi::SET_YAW | moddedmc_api::abi::SET_MOTION,
        yaw: view.yaw,
        motion: [0.0; 3],
        ..Default::default()
    });
    true
}

pub(super) fn orient(actor: entities::Entity<'_>, yaw: f32) {
    let _ = actor.change(&moddedmc_api::abi::EntityChange {
        mask: moddedmc_api::abi::SET_YAW,
        yaw,
        ..Default::default()
    });
}

pub(super) fn drive_horse(
    horse: entities::Entity<'_>,
    cart: &Cart,
    motion: [f64; 3],
    has_driver: bool,
) {
    let _ = horse.equine_control(true, has_driver.then_some(cart.speed));
    let motion = if cart.speed.abs() > 0.005 {
        [motion[0], 0.0, motion[2]]
    } else {
        [0.0; 3]
    };
    let mut change = moddedmc_api::abi::EntityChange {
        mask: moddedmc_api::abi::SET_MOTION,
        motion,
        ..Default::default()
    };
    if has_driver {
        change.mask |= moddedmc_api::abi::SET_YAW
            | moddedmc_api::abi::SET_BODY_YAW
            | moddedmc_api::abi::SET_HEAD_YAW;
        change.yaw = cart.yaw;
        change.body_yaw = cart.yaw + cart.steering / 2.0;
        change.head_yaw = cart.yaw + cart.steering;
        let _ = horse.set_pitch(0.0);
    }
    let _ = horse.change(&change);
}

fn gravity_step(vertical: f64, grounded: bool) -> f64 {
    // A tiny downward support probe also detects a ledge when the previous
    // tick was grounded, while keeping the released 0.15 acceleration in air.
    if grounded {
        -1.0e-5
    } else {
        (vertical - 0.15).max(-64.0)
    }
}

fn push_delta(offset: [f64; 2], speed: f32) -> Option<[f64; 2]> {
    let squared = offset[0] * offset[0] + offset[1] * offset[1];
    if squared < 0.01 || !squared.is_finite() {
        return None;
    }
    let length = squared.sqrt();
    let scale = (1.0 / length).min(1.0) * f64::from(0.05 + speed) / length;
    Some(offset.map(|v| v * scale))
}

pub(super) fn move_vehicle(
    runtime: Runtime,
    world: World<'_>,
    actor: native_entity::Actor<'_>,
    yaw: f32,
    speed: f32,
    mut motion: [f64; 3],
) {
    let entity = actor.entity;
    let Some(view) = entity.view() else { return };
    let riders = runtime.apis.mobs.passengers(entity);
    if let Some(body) = entity.body() {
        let min = [body.min[0] - 0.3, body.min[1] + 0.01, body.min[2] - 0.3];
        let max = [body.max[0] + 0.3, body.max[1] - 0.01, body.max[2] + 0.3];
        for id in runtime.apis.entities.entities_matching(
            world,
            min,
            max,
            entity.id(),
            ENTITY_NO_PHYSICS | ENTITY_PUSH_IGNORED,
        ) {
            if riders.contains(&id) {
                continue;
            }
            runtime.apis.entities.with_entity(world, id, |target| {
                if target.vehicle().is_some() || !runtime.apis.mobs.passengers(target).is_empty() {
                    return;
                }
                let Some(other) = target.view() else { return };
                if other.kind & (ENTITY_LIVING | ENTITY_PLAYER) == 0
                    || target.flags() & ENTITY_ALIVE == 0
                {
                    return;
                }
                if let Some([dx, dz]) = push_delta(
                    [
                        other.position[0] - view.position[0],
                        other.position[2] - view.position[2],
                    ],
                    speed,
                ) {
                    let _ = target.change(&moddedmc_api::abi::EntityChange {
                        mask: moddedmc_api::abi::SET_MOTION,
                        motion: [other.motion[0] + dx, other.motion[1], other.motion[2] + dz],
                        ..Default::default()
                    });
                }
            });
        }
    }
    motion[1] = gravity_step(view.motion[1], view.on_ground);
    let _ = entity.change(&moddedmc_api::abi::EntityChange {
        mask: moddedmc_api::abi::SET_YAW | moddedmc_api::abi::SET_MOTION,
        yaw,
        motion,
        ..Default::default()
    });
    entity.move_by(motion);
}

const fn seat_admission(allowed: u8) -> native_entity::SeatPolicy {
    native_entity::SeatPolicy {
        allowed,
        rotate: 0,
        floor_search: false,
        yaw_limit: 180.,
    }
}

pub(super) fn configure_machine_seat(actor: native_entity::Actor<'_>, machine: &Machine) {
    let seat = machine_seat(machine.kind());
    orient(actor.entity, machine.yaw);
    let dismount = [seat[0], 0., seat[2]];
    if actor.configure_seats(&[seat], &[dismount]) {
        let _ = actor.set_seat_dismounts(&[dismount]);
        let _ = actor.set_seat_policies(&[seat_admission(
            native_entity::seat_rider::PLAYER | native_entity::seat_rider::LIVING,
        )]);
    }
}

pub(super) fn configure_cart_seats(actor: native_entity::Actor<'_>, cart: &Cart) {
    orient(actor.entity, cart.yaw);
    match cart.kind {
        CartKind::Transport => {
            if actor.configure_seats(&TRANSPORT_SEATS, &TRANSPORT_SEATS) {
                let _ = actor.set_seat_dismounts(&TRANSPORT_SEATS);
                let _ = actor.set_seat_policies(&[seat_admission(
                    native_entity::seat_rider::PLAYER | native_entity::seat_rider::LIVING,
                )]);
            }
        }
        CartKind::SmallHorse => {
            if actor.configure_seats(&HORSE_CART_SEATS, &HORSE_CART_DISMOUNTS[..1]) {
                let _ = actor.set_seat_dismounts(&HORSE_CART_DISMOUNTS);
                let _ = actor.set_seat_policies(&[
                    seat_admission(native_entity::seat_rider::PLAYER),
                    seat_admission(native_entity::seat_rider::EQUINE),
                ]);
            }
        }
    }
}

// Release damage keys, rather than death-message aliases: campfire and in_fire
// share a message in modern Minecraft but are different damage sources.
fn accepts_vehicle_damage(registry_key: &str, actor_tick: i32, amount: f32) -> bool {
    amount.is_finite()
        && amount > 0.0
        && !matches!(
            registry_key,
            "minecraft:cactus" | "minecraft:freeze" | "minecraft:hot_floor" | "minecraft:thorns"
        )
        && (!matches!(registry_key, "minecraft:in_fire" | "minecraft:on_fire")
            || actor_tick % 20 == 0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Destruction {
    Survive,
    Kill,
    Discard,
}

fn destruction(dead: bool, creative_crouching: bool) -> Destruction {
    if dead {
        Destruction::Kill
    } else if creative_crouching {
        Destruction::Discard
    } else {
        Destruction::Survive
    }
}

fn repair_amount(max_health: f32, bonus: u32) -> u32 {
    (max_health * 0.05 + bonus as f32) as u32
}

pub(super) fn damage_vehicle(event: native_entity::DamageEvent<'_>) -> bool {
    let (Some(key), Some(actor_tick)) = (event.registry_key, event.actor_tick) else {
        return false;
    };
    if !accepts_vehicle_damage(key, actor_tick, event.amount) {
        return false;
    }
    let Some(runtime) = RUNTIME.get().copied() else {
        return false;
    };
    let (Some(expected), Some(uuid), Some(view)) = (
        runtime.apis.actors.data(event.actor),
        runtime.apis.mobs.uuid(event.actor),
        event.actor.view(),
    ) else {
        return false;
    };
    let Ok(mut data) = serde_json::from_slice::<ActorData>(&expected) else {
        return false;
    };
    let creative_crouching = event.cause.is_some_and(|source| {
        runtime.apis.mobs.game_mode(source) == Some(1)
            && source.flags() & moddedmc_api::entities::ENTITY_SNEAKING != 0
    });
    let key = uuid_key(&uuid);
    let dead = match &mut data {
        ActorData::Machine(machine) => {
            if let Some(record) = cache_get(&key)
                && record.machine.revision > machine.revision
            {
                *machine = record.machine;
            }
            if !machine.validate() || machine.health <= 0.0 {
                return false;
            }
            machine.damage(event.amount)
        }
        ActorData::Cart(cart) if cart.validate() && cart.health > 0.0 => cart.damage(event.amount),
        _ => return false,
    };
    let outcome = destruction(dead, creative_crouching);
    if outcome == Destruction::Discard
        && let ActorData::Cart(cart) = &mut data
    {
        cart.mark_creative_discard();
    }
    let Some(replacement) = encode_actor(&data) else {
        return false;
    };
    // Serialized non-player passengers cannot participate in the root
    // transaction. For damage-only state changes, preserve the existing live
    // actor preimage and let the later root discard journal checkpoint it.
    // No inventory transfer is performed on this path.
    let has_npc_passenger = runtime
        .apis
        .mobs
        .passengers(event.actor)
        .into_iter()
        .any(|id| {
            runtime
                .apis
                .entities
                .with_entity(event.world, id, |rider| {
                    rider
                        .view()
                        .is_some_and(|view| view.kind & ENTITY_PLAYER == 0)
                })
                .unwrap_or(false)
        });
    let accepted = if has_npc_passenger {
        runtime.apis.actors.data(event.actor).as_deref() == Some(expected.as_slice())
            && runtime.apis.actors.set_data(event.actor, &replacement)
    } else {
        runtime.apis.actor_transactions.compare(
            event.world,
            event.actor,
            uuid,
            None,
            &[],
            Some(PayloadEdit {
                expected: &expected,
                replacement: &replacement,
            }),
            &[],
        )
    };
    if !accepted {
        return false;
    }
    let cart_kind = match &data {
        ActorData::Cart(cart) => Some(cart.kind),
        _ => None,
    };
    if let ActorData::Machine(machine) = data
        && !cache_machine(
            runtime,
            event.world,
            key,
            MachineRecord {
                dimension: event
                    .world
                    .dimension_id()
                    .unwrap_or("minecraft:overworld")
                    .to_owned(),
                position: view.position,
                machine,
            },
            true,
        )
    {
        moddedmc_api::warn("siegeweapons: failed to refresh weapon index after damage");
    }
    let _ = runtime.apis.effects.emit_game_event(
        event.world,
        "minecraft:entity_damage",
        view.position,
        event.cause.or(event.source).map(|source| source.id()),
    );
    if event.amount > 10.0 {
        let [x, y, z] = view.position;
        play_sound(
            runtime,
            event.world,
            [x, y + 4.0, z],
            "siegeweapons:siegeweapon_hit",
            3.3,
        );
    }
    if outcome != Destruction::Survive {
        if let Some(kind) = cart_kind {
            if kind == CartKind::SmallHorse {
                cart_inventory::unloaded(event.world, uuid);
            }
            // The actor tick queues the saved zero-health state for disposal
            // during the serial content tick.
        } else {
            event.actor.discard();
        }
    }
    true
}

fn ammunition(item: &str) -> Option<Ammunition> {
    match item {
        "minecraft:cobblestone" => Some(Ammunition::Cobble),
        COBBLE_CLUSTER => Some(Ammunition::Cluster),
        FIRE_POT => Some(Ammunition::FirePot),
        EXPLOSION_POT => Some(Ammunition::ExplosivePot),
        BALLISTA_BOLT => Some(Ammunition::BallistaBolt),
        _ => None,
    }
}

pub(super) fn supply_operator(
    world: World<'_>,
    actor: moddedmc_api::entities::Entity<'_>,
    rider: moddedmc_api::entities::Entity<'_>,
    owner: [u8; 16],
    material: &str,
    rider_data: PayloadEdit<'_>,
) -> bool {
    let (Some(runtime), Ok(transaction)) = (
        RUNTIME.get().copied(),
        native_entity::require_rider_transaction(),
    ) else {
        return false;
    };
    let (Some(expected), Some(uuid), Some(view)) = (
        runtime.apis.actors.data(actor),
        runtime.apis.mobs.uuid(actor),
        actor.view(),
    ) else {
        return false;
    };
    let Ok(ActorData::Machine(mut machine)) = serde_json::from_slice(&expected) else {
        return false;
    };
    let key = uuid_key(&uuid);
    if let Some(record) = cache_get(&key)
        && record.machine.revision > machine.revision
    {
        machine = record.machine;
    }
    if machine.owner != owner || !machine.validate() || machine.health <= 0.0 {
        return false;
    }
    let repair = material == moddedmc_api::services::siege_operator::REPAIR;
    if repair {
        if machine.health >= 90.0 {
            return false;
        }
        let amount = repair_amount(machine.max_health(), rand::random_range(0..5));
        if machine.repair(amount) == 0 {
            return false;
        }
    } else if !ammunition(material).is_some_and(|ammo| machine.load_ammunition(ammo)) {
        return false;
    }
    let kind = machine.kind();
    let Some(replacement) = encode_actor(&ActorData::Machine(machine.clone())) else {
        return false;
    };
    if !transaction.compare(
        world,
        actor,
        rider,
        PayloadEdit {
            expected: &expected,
            replacement: &replacement,
        },
        rider_data,
    ) {
        return false;
    }
    if !cache_machine(
        runtime,
        world,
        key,
        MachineRecord {
            dimension: world
                .dimension_id()
                .unwrap_or("minecraft:overworld")
                .to_owned(),
            position: view.position,
            machine,
        },
        true,
    ) {
        moddedmc_api::warn("siegeweapons: failed to refresh weapon index after operator supply");
    }
    let (sound, volume) = if repair {
        ("minecraft:block.wood.place", 1.0)
    } else {
        audio::loaded(kind)
    };
    play_sound(runtime, world, view.position, sound, volume);
    true
}

fn debit_one(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut tag: BTreeMap<String, Value> = fastnbt::from_bytes(bytes).ok()?;
    match tag.get_mut("count")? {
        Value::Int(1) => Some(Vec::new()),
        Value::Int(count) if *count > 1 => {
            *count -= 1;
            fastnbt::to_bytes(&tag).ok()
        }
        _ => None,
    }
}

/// Mounted right-click loads only the rider's own ballista. Reuse the same
/// deferred guarded inventory/payload transaction as direct vehicle use.
pub(super) fn load_mounted_bolt(ctx: &mut ItemUse<'_>, runtime: Runtime) -> ItemUseResult {
    let Some(player) = ctx.player.filter(|_| ctx.main_hand) else {
        return ItemUseResult::Pass;
    };
    let Some(expected) = ctx.stack.read() else {
        return ItemUseResult::Pass;
    };
    if queue_mounted_bolt(runtime, ctx.world, player, Some(&expected)) {
        ItemUseResult::Handled
    } else {
        ItemUseResult::Pass
    }
}

pub(super) fn queue_mounted_bolt(
    runtime: Runtime,
    world: World<'_>,
    player: Entity<'_>,
    expected_hand: Option<&[u8]>,
) -> bool {
    let (Some(vehicle), Some(slot), Some(player_uuid)) = (
        player.vehicle(),
        player.player_selected_slot().filter(|slot| *slot < 9),
        runtime.apis.mobs.uuid(player),
    ) else {
        return false;
    };
    let Some(held) = player.player_inventory_stack(slot) else {
        return false;
    };
    if player.player_inventory_item(slot).as_deref() != Some(BALLISTA_BOLT)
        || expected_hand.is_some_and(|expected| expected != held)
    {
        return false;
    }
    let Some(after) = debit_one(&held) else {
        return false;
    };
    runtime
        .apis
        .entities
        .with_entity(world, vehicle, |actor| {
            if runtime.apis.actors.passenger_seat(actor, player.id()) != Some(0) {
                return false;
            }
            let (Some(expected), Some(uuid)) = (
                runtime.apis.actors.data(actor),
                runtime.apis.mobs.uuid(actor),
            ) else {
                return false;
            };
            let Ok(ActorData::Machine(mut machine)) = serde_json::from_slice(&expected) else {
                return false;
            };
            if let Some(record) = cache_get(&uuid_key(&uuid))
                && record.machine.revision > machine.revision
            {
                machine = record.machine;
            }
            if !machine.load_ammunition(Ammunition::BallistaBolt) {
                return false;
            }
            let Some(replacement) = encode_actor(&ActorData::Machine(machine)) else {
                return false;
            };
            let mut actions = pending().lock().unwrap_or_else(|p| p.into_inner());
            if actions.len() >= MAX_MACHINES || actions.contains_key(&uuid) {
                return false;
            }
            actions.insert(
                uuid,
                PendingUse {
                    player: player_uuid,
                    mounted: true,
                    selected_slot: slot,
                    expected,
                    replacement,
                    slots: vec![(slot, held, after)],
                    loaded: Some(WeaponKind::Ballista),
                    name: None,
                    repaired: false,
                },
            );
            true
        })
        .unwrap_or(false)
}

fn name_component(value: &Value, depth: u8) -> Option<serde_json::Value> {
    if depth > 32 {
        return None;
    }
    Some(match value {
        Value::String(text) => serde_json::Value::String(text.clone()),
        Value::Compound(fields) => {
            let mut result = serde_json::Map::new();
            for (key, value) in fields {
                let child = match (key.as_str(), value) {
                    (
                        "bold" | "italic" | "underlined" | "strikethrough" | "obfuscated",
                        Value::Byte(flag),
                    ) => serde_json::Value::Bool(*flag != 0),
                    _ => name_component(value, depth + 1)?,
                };
                result.insert(key.clone(), child);
            }
            serde_json::Value::Object(result)
        }
        Value::List(values) => serde_json::Value::Array(
            values
                .iter()
                .map(|v| name_component(v, depth + 1))
                .collect::<Option<Vec<_>>>()?,
        ),
        Value::Byte(n) => serde_json::json!(n),
        Value::Short(n) => serde_json::json!(n),
        Value::Int(n) => serde_json::json!(n),
        Value::Long(n) => serde_json::json!(n),
        Value::Float(n) => serde_json::json!(n),
        Value::Double(n) => serde_json::json!(n),
        _ => return None,
    })
}

fn tag_name(bytes: &[u8]) -> Option<String> {
    let tag: BTreeMap<String, Value> = fastnbt::from_bytes(bytes).ok()?;
    let Value::Compound(components) = tag.get("components")? else {
        return None;
    };
    let value = components.get("minecraft:custom_name")?;
    if !matches!(
        value,
        Value::String(_) | Value::Compound(_) | Value::List(_)
    ) {
        return None;
    }
    let name = serde_json::to_string(&name_component(value, 0)?).ok()?;
    (name.len() <= 4096).then_some(name)
}

pub(super) fn use_vehicle(ctx: &mut UseMob<'_>) -> UseResult {
    let (Some(runtime), Some(player), Some(actor)) = (RUNTIME.get().copied(), ctx.player, ctx.mob)
    else {
        return UseResult::Pass;
    };
    // The release always checks the selected main-hand item.
    let Some(slot) = player.player_selected_slot().filter(|slot| *slot < 9) else {
        return UseResult::Pass;
    };
    let Some(item) = player.player_inventory_item(slot) else {
        return UseResult::Pass;
    };
    let ammo = ammunition(&item);
    let repair = item == "minecraft:iron_nugget" || item == REPAIR_KIT;
    let rename = item == "minecraft:name_tag";
    if ammo.is_none() && !repair && !rename {
        return UseResult::Pass;
    }
    let (Some(held), Some(expected), Some(uuid), Some(player_uuid)) = (
        player.player_inventory_stack(slot),
        runtime.apis.actors.data(actor),
        runtime.apis.mobs.uuid(actor),
        runtime.apis.mobs.uuid(player),
    ) else {
        return UseResult::Fail;
    };
    let Ok(mut data) = serde_json::from_slice::<ActorData>(&expected) else {
        return UseResult::Pass;
    };
    if ctx.main_hand && ctx.stack.read().as_deref() != Some(held.as_slice()) {
        return UseResult::Fail;
    }
    if !matches!(fastnbt::from_bytes::<BTreeMap<String, Value>>(&held).ok().and_then(|mut tag| tag.remove("id")), Some(Value::String(id)) if id == item)
    {
        return UseResult::Fail;
    }
    let name = if rename {
        let Some(name) = tag_name(&held) else {
            return UseResult::Pass;
        };
        Some(name)
    } else {
        None
    };
    let key = uuid_key(&uuid);
    if let ActorData::Machine(machine) = &mut data
        && let Some(record) = cache_get(&key)
        && record.machine.revision > machine.revision
    {
        *machine = record.machine;
    }
    let mut plank = None;
    if item == "minecraft:iron_nugget" {
        plank = (0..=40)
            .filter(|&i| i != slot && !(36..40).contains(&i))
            .find_map(|i| {
                let stack = player.player_inventory_stack(i)?;
                (runtime.apis.stacks.in_tag(&stack, "minecraft:planks") == Some(true))
                    .then_some((i, stack))
            });
        if plank.is_none() {
            return UseResult::Pass;
        }
    }
    let mut loaded = None;
    let changed = match &mut data {
        ActorData::Machine(machine) if machine.validate() && machine.health > 0.0 => {
            if let Some(name) = &name {
                machine.custom_name = Some(name.clone());
                machine.revision = machine.revision.saturating_add(1);
                true
            } else if let Some(ammo) = ammo {
                if machine.load_ammunition(ammo) {
                    loaded = Some(machine.kind());
                    true
                } else {
                    false
                }
            } else if repair && machine.health < machine.max_health() {
                let amount = repair_amount(machine.max_health(), rand::random_range(0..5));
                machine.repair(amount);
                true
            } else {
                false
            }
        }
        ActorData::Cart(cart) if cart.validate() && cart.health > 0.0 => {
            if let Some(name) = &name {
                cart.custom_name = Some(name.clone());
                cart.revision = cart.revision.saturating_add(1);
                true
            } else if repair && cart.health < cart.max_health() {
                let amount = repair_amount(cart.max_health(), rand::random_range(0..5));
                cart.repair(amount);
                true
            } else {
                false
            }
        }
        _ => false,
    };
    if !changed {
        return UseResult::Pass;
    }
    let Some(replacement) = encode_actor(&data) else {
        return UseResult::Fail;
    };
    // The source consumes ammunition even for creative players, while repair
    // exempts creative players from both debits.
    let spend = (!repair && !rename) || !ctx.creative;
    let mut owned = Vec::new();
    for (slot, before) in std::iter::once((slot, held)).chain(plank) {
        let after = if spend {
            let Some(after) = debit_one(&before) else {
                return UseResult::Fail;
            };
            after
        } else {
            before.clone()
        };
        owned.push((slot, before, after));
    }
    // The held-use callback runs with a staged hand guard, so the native
    // inventory transaction is deliberately deferred until the actor tick.
    // No slot, actor or index is changed until the guarded transaction succeeds.
    let mut actions = pending().lock().unwrap_or_else(|p| p.into_inner());
    if actions.len() >= MAX_MACHINES || actions.contains_key(&uuid) {
        return UseResult::Fail;
    }
    actions.insert(
        uuid,
        PendingUse {
            player: player_uuid,
            mounted: false,
            selected_slot: slot,
            expected,
            replacement,
            slots: owned,
            loaded,
            name,
            repaired: repair,
        },
    );
    UseResult::Consume
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repair_amount_matches_release_integer_conversion() {
        for bonus in 0..5 {
            assert_eq!(repair_amount(600.0, bonus), 30 + bonus);
            assert_eq!(repair_amount(200.0, bonus), 10 + bonus);
            assert_eq!(repair_amount(250.0, bonus), 12 + bonus);
            assert_eq!(repair_amount(1.0, bonus), bonus);
        }
    }

    #[test]
    fn lethal_hits_take_precedence_over_creative_crouch_removal() {
        assert_eq!(destruction(false, false), Destruction::Survive);
        assert_eq!(destruction(false, true), Destruction::Discard);
        assert_eq!(destruction(true, false), Destruction::Kill);
        assert_eq!(destruction(true, true), Destruction::Kill);
    }

    #[test]
    fn release_vehicle_immunities_do_not_cancel_other_damage() {
        for key in [
            "minecraft:cactus",
            "minecraft:freeze",
            "minecraft:hot_floor",
            "minecraft:thorns",
        ] {
            assert!(!accepts_vehicle_damage(key, 20, 5.0), "{key}");
        }
        for key in [
            "minecraft:player_attack",
            "minecraft:arrow",
            "minecraft:explosion",
            "minecraft:lava",
            "minecraft:campfire",
            "custom:in_fire",
        ] {
            assert!(accepts_vehicle_damage(key, 19, 5.0), "{key}");
        }
        for key in ["minecraft:in_fire", "minecraft:on_fire"] {
            assert!(!accepts_vehicle_damage(key, 19, 5.0));
            assert!(accepts_vehicle_damage(key, 20, 5.0));
            assert!(!accepts_vehicle_damage(key, 21, 5.0));
            assert!(accepts_vehicle_damage(key, 40, 5.0));
        }
        for amount in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            assert!(!accepts_vehicle_damage(
                "minecraft:player_attack",
                20,
                amount
            ));
        }
    }

    #[test]
    fn name_tags_preserve_text_and_boolean_style() {
        let stack = fastnbt::to_bytes(&fastnbt::nbt!({
            "id": "minecraft:name_tag", "count": 1i32,
            "components": {"minecraft:custom_name": {"text": "Ram", "bold": 1i8}}
        }))
        .unwrap();
        let name: serde_json::Value = serde_json::from_str(&tag_name(&stack).unwrap()).unwrap();
        assert_eq!(name, serde_json::json!({"text": "Ram", "bold": true}));
        assert!(tag_name(&debit_one(&stack).unwrap()).is_none());
    }

    #[test]
    fn weapon_seats_match_release_local_offsets() {
        assert_eq!(machine_seat(WeaponKind::Catapult), [1.0, 0.0, -2.5]);
        assert_eq!(
            machine_seat(WeaponKind::Ballista),
            [0.0, 0.0, -f64::from(1.8_f32)]
        );
    }

    #[test]
    fn horse_cart_seats_and_unhitch_position_match_release() {
        assert_eq!(HORSE_CART_SEATS[0], [0.0, 0.8, f64::from(1.8_f32)]);
        assert_eq!(HORSE_CART_SEATS[1], [0.0, 0.0, f64::from(3.1_f32)]);
        assert_eq!(HORSE_CART_DISMOUNTS, [[-1.5, 0.0, 0.0], [1.5, 0.0, 0.0]]);
    }

    #[test]
    fn vehicle_gravity_and_push_follow_source_rates() {
        assert!((gravity_step(-0.15, false) + 0.3).abs() < 1e-12);
        assert_eq!(gravity_step(-1.0, true), -1e-5);
        assert_eq!(push_delta([0.0, 0.0], 0.0), None);
        let force = push_delta([2.0, 0.0], 0.15).unwrap();
        assert!((force[0] - 0.1).abs() < 1e-7);
        assert_eq!(force[1], 0.0);
    }

    #[test]
    fn vanilla_cobblestone_is_catapult_ammunition() {
        assert_eq!(
            ammunition("minecraft:cobblestone"),
            Some(Ammunition::Cobble)
        );
        assert_eq!(ammunition("minecraft:stone"), None);
        assert_eq!(ammunition(COBBLE_SHOT), None);
        assert_eq!(ammunition(BALLISTA_BOLT), Some(Ammunition::BallistaBolt));
    }

    #[test]
    fn debit_preserves_component_payload_and_clears_last_item() {
        let mut tag = BTreeMap::from([
            (
                "id".to_owned(),
                Value::String("minecraft:oak_planks".to_owned()),
            ),
            ("count".to_owned(), Value::Int(2)),
            ("components".to_owned(), Value::Compound(Default::default())),
        ]);
        let bytes = fastnbt::to_bytes(&tag).unwrap();
        let reduced = debit_one(&bytes).unwrap();
        tag.insert("count".to_owned(), Value::Int(1));
        assert_eq!(
            fastnbt::from_bytes::<BTreeMap<String, Value>>(&reduced).unwrap(),
            tag
        );
        assert!(debit_one(&reduced).unwrap().is_empty());
        assert!(debit_one(&[]).is_none());
    }
}
