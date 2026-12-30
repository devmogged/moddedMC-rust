//! DragonInventoryMenu: two attachment slots and species-specific persistent cargo.
use super::{CHEST, SADDLE, Tamed, tamed, with_attachment_lock};
use crate::{EFFECTS, ENTITIES, MOBS, STACKS};
use fastnbt::Value;
use moddedmc_api::{
    abi::MENU_ROUTE_PLAYER_FALLBACK,
    content::World,
    entities::{ENTITY_ALIVE, Entity},
    inventory_menu::{Access, ManagedChange, ManagedSlots, Validity},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};

const DATA: &str = "saintsdragons:cargo";
const MAX_CARGO: usize = 15;
const SLOTS: usize = 18;
const STATE_SLOT: usize = SLOTS - 1;
const LIMITS: [u8; SLOTS] = [1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
type Stack = HashMap<String, Value>;
type Reopen = ([u8; 16], &'static str, [u8; 16]);
static REOPEN: LazyLock<Mutex<Vec<Reopen>>> = LazyLock::new(Mutex::default);
static HAS_REOPEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[derive(Clone, Serialize, Deserialize)]
struct Cargo {
    revision: i32,
    slots: Vec<Stack>,
}

impl Default for Cargo {
    fn default() -> Self {
        Self {
            revision: 0,
            slots: vec![Stack::new(); MAX_CARGO],
        }
    }
}

impl Cargo {
    fn load(mob: Entity<'_>) -> Option<Self> {
        match mob.data(DATA) {
            None => Some(Self::default()),
            Some(bytes) => {
                let cargo: Self = fastnbt::from_bytes(&bytes).ok()?;
                (cargo.slots.len() == MAX_CARGO).then_some(cargo)
            }
        }
    }

    fn save(&self, mob: Entity<'_>) -> bool {
        fastnbt::to_bytes(self).is_ok_and(|bytes| mob.set_data(DATA, &bytes))
    }

    fn inventory(&self, mob: Entity<'_>, state: Tamed) -> u64 {
        (1 << 63)
            | (u64::from(state.chest) << 62)
            | (u64::from(state.saddle) << 61)
            | ((self.revision as u64 & 0x1fff_ffff) << 32)
            | u64::from(mob.id() as u32)
    }

    fn stacks(
        &self,
        state: Tamed,
        entity: i32,
        context: &[u8; 18],
    ) -> Option<Vec<Option<Vec<u8>>>> {
        let mut stacks = vec![Stack::new(); SLOTS];
        if state.saddle {
            stacks[0] = attachment(SADDLE);
        }
        if state.chest {
            stacks[1] = attachment(CHEST);
            stacks[2..2 + MAX_CARGO].clone_from_slice(&self.slots);
        }
        stacks[STATE_SLOT] = screen_marker(
            state,
            usize::from(context[16]),
            entity,
            *context.first_chunk::<16>()?,
        );
        stacks
            .iter()
            .map(|stack| {
                if stack.is_empty() {
                    Some(None)
                } else {
                    fastnbt::to_bytes(stack).ok().map(Some)
                }
            })
            .collect()
    }
}

fn screen_marker(state: Tamed, capacity: usize, entity: i32, uuid: [u8; 16]) -> Stack {
    let mut stack = attachment("minecraft:paper");
    stack.insert(
        "components".into(),
        Value::Compound(HashMap::from([(
            "minecraft:custom_data".into(),
            Value::Compound(HashMap::from([(
                "moddedmc:screen_state".into(),
                Value::Compound(HashMap::from([
                    ("entity".into(), Value::Int(entity)),
                    (
                        "uuid".into(),
                        Value::String(format!("{:032x}", u128::from_be_bytes(uuid))),
                    ),
                    ("hide_cargo".into(), Value::Int(i32::from(!state.chest))),
                    (
                        "hide_last_row".into(),
                        Value::Int(i32::from(!state.chest || capacity < 15)),
                    ),
                    (
                        "cargo_two_rows".into(),
                        Value::Int(i32::from(state.chest && capacity == 10)),
                    ),
                    (
                        "cargo_three_rows".into(),
                        Value::Int(i32::from(state.chest && capacity == 15)),
                    ),
                ])),
            )])),
        )])),
    );
    stack
}

fn attachment(id: &str) -> Stack {
    HashMap::from([
        ("id".into(), Value::String(id.into())),
        ("count".into(), Value::Int(1)),
    ])
}

fn item(stack: &Stack) -> Option<&str> {
    match stack.get("id")? {
        Value::String(id) => Some(id),
        _ => None,
    }
}

fn capacity(mob: Entity<'_>) -> Option<usize> {
    equipment_capacity(MOBS.get()?.kind(mob)?)
}

fn equipment_capacity(kind: &str) -> Option<usize> {
    match kind {
        "saintsdragons:cindervane"
        | "saintsdragons:stegonaut"
        | "saintsdragons:hakuguma"
        | "saintsdragons:sylvestria" => Some(15),
        kind if super::release_equipment::armor_for(kind).is_some() => Some(0),
        "saintsdragons:atroxiia" => Some(10),
        _ => None,
    }
}

pub(crate) fn is_context(bytes: &[u8]) -> bool {
    bytes.len() == 18
}

fn context(mob: Entity<'_>, state: Tamed) -> Option<[u8; 18]> {
    let mut context = [0; 18];
    context[..16].copy_from_slice(&MOBS.get()?.uuid(mob)?);
    context[16] = capacity(mob)? as u8;
    context[17] = u8::from(state.saddle) | (u8::from(state.chest) << 1);
    Some(context)
}

fn access(context: &[u8; 18]) -> [Access; SLOTS] {
    let saddle = context[17] & 1 != 0;
    let chest = context[17] & 2 != 0;
    std::array::from_fn(|i| match i {
        0 => Access {
            take: saddle && !chest,
            insert: !saddle,
        },
        1 => Access {
            take: chest,
            insert: context[16] != 0 && saddle && !chest,
        },
        _ => {
            let active = chest && i < 2 + usize::from(context[16]);
            Access {
                take: active,
                insert: active,
            }
        }
    })
}

fn accessible(player: Entity<'_>, mob: Entity<'_>, state: Tamed, opening: bool) -> bool {
    let Some(mobs) = MOBS.get() else { return false };
    mob.flags() & ENTITY_ALIVE != 0
        && mobs.uuid(player) == Some(state.owner)
        && mob.view().zip(player.view()).is_some_and(|(a, b)| {
            let distance_squared = a
                .position
                .iter()
                .zip(b.position)
                .map(|(a, b)| (a - b).powi(2))
                .sum::<f64>();
            in_menu_range(distance_squared, opening)
        })
}

fn in_menu_range(distance_squared: f64, opening: bool) -> bool {
    if opening {
        distance_squared <= 64.0
    } else {
        distance_squared < 64.0
    }
}

pub(crate) fn open(world: World<'_>, rider: Entity<'_>, mob: Entity<'_>) {
    let Some(mobs) = MOBS.get() else { return };
    if mobs.passengers(mob).first() != Some(&rider.id()) {
        return;
    }
    open_checked(world, rider, mob);
}

pub(super) fn open_equipment(world: World<'_>, rider: Entity<'_>, mob: Entity<'_>) {
    let Some(mobs) = MOBS.get() else { return };
    if !crate::eggs::is_juvenile(mob)
        && tamed(mob).is_some_and(|s| !s.saddle && mobs.uuid(rider) == Some(s.owner))
    {
        open_checked(world, rider, mob);
    }
}

fn open_checked(world: World<'_>, rider: Entity<'_>, mob: Entity<'_>) {
    let Some((menus, kind)) = crate::crucible::managed_menu() else {
        return;
    };
    let (Some(player), Some(state), Some(cargo)) =
        (rider.as_player(), tamed(mob), Cargo::load(mob))
    else {
        return;
    };
    let Some(context) = context(mob, state) else {
        return;
    };
    if !accessible(rider, mob, state, true) {
        return;
    }
    // Attachment transitions invalidate the old view; tick_reopen opens the updated one.
    let inventory = cargo.inventory(mob, state);
    menus.open_limited(
        &player,
        kind,
        inventory,
        "moddedmc:screen/saintsdragons:dragon_inventory",
        ManagedSlots {
            world,
            access: &access(&context),
            controls: &[],
            context: &context,
        },
        &LIMITS,
        || {
            let current = Cargo::load(mob)?;
            let state = tamed(mob)?;
            (current.inventory(mob, state) == inventory)
                .then(|| current.stacks(state, mob.id(), &context))
                .flatten()
        },
    );
}

/// Reopen only after the transaction has released the host's menu/cursor locks.
pub(crate) fn tick_reopen(world: World<'_>) {
    if !HAS_REOPEN.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let (Some(mobs), Some(entities), Some(dimension)) =
        (MOBS.get(), ENTITIES.get(), world.dimension_id())
    else {
        return;
    };
    let ready = {
        let mut pending = REOPEN.lock().unwrap_or_else(PoisonError::into_inner);
        let mut ready = Vec::new();
        pending.retain(|entry| {
            if entry.1 == dimension {
                ready.push(*entry);
                false
            } else {
                true
            }
        });
        if pending.is_empty() {
            HAS_REOPEN.store(false, std::sync::atomic::Ordering::Relaxed);
        }
        ready
    };
    for (owner, _, dragon) in ready {
        let (Some(rider), Some(mob)) = (mobs.by_uuid(world, &owner), mobs.by_uuid(world, &dragon))
        else {
            continue;
        };
        entities.with_entity(world, rider, |rider| {
            if rider.vehicle() == Some(mob) {
                entities.with_entity(world, mob, |mob| open(world, rider, mob));
            }
        });
    }
}

fn matches(mob: Entity<'_>, state: Tamed, cargo: &Cargo, inventory: u64, expected: &[u8]) -> bool {
    context(mob, state)
        .as_ref()
        .is_some_and(|ctx| ctx == expected)
        && cargo.inventory(mob, state) == inventory
}

pub(crate) fn valid(view: Validity<'_>) -> bool {
    let Some(entities) = ENTITIES.get() else {
        return false;
    };
    view.player
        .with_entity_context(|world, rider| {
            world.id() == view.world.id()
                && entities.with_entity(world, view.inventory as i32, |mob| {
                    tamed(mob)
                        .zip(Cargo::load(mob))
                        .is_some_and(|(state, cargo)| {
                            accessible(rider, mob, state, false)
                                && matches(mob, state, &cargo, view.inventory, view.context)
                        })
                }) == Some(true)
        })
        .unwrap_or(false)
}

pub(crate) fn accepts(context: &[u8], slot: u8, bytes: &[u8]) -> bool {
    let Ok(context) = <&[u8; 18]>::try_from(context) else {
        return false;
    };
    let Some(access) = access(context).get(usize::from(slot)).copied() else {
        return false;
    };
    if !access.insert {
        return false;
    }
    match slot {
        0 | 1 => fastnbt::from_bytes::<Stack>(bytes)
            .ok()
            .is_some_and(|stack| item(&stack) == Some(if slot == 0 { SADDLE } else { CHEST })),
        _ => true,
    }
}

pub(crate) fn route(context: &[u8], bytes: &[u8]) -> u64 {
    for slot in 0..2 {
        if accepts(context, slot, bytes) {
            return 1 << slot;
        }
    }
    (2..SLOTS as u8)
        .filter(|&slot| accepts(context, slot, bytes))
        .fold(MENU_ROUTE_PLAYER_FALLBACK, |mask, slot| mask | (1 << slot))
}

fn installed(stack: &Stack, id: &str) -> Option<bool> {
    if stack.is_empty() {
        Some(false)
    } else if item(stack) == Some(id) && stack.get("count") == Some(&Value::Int(1)) {
        Some(true)
    } else {
        None
    }
}

pub(crate) fn changed(mut event: ManagedChange<'_>) {
    let (Some(entities), Some(mobs)) = (ENTITIES.get(), MOBS.get()) else {
        return;
    };
    let Some(proposed) = event
        .change
        .slots()
        .map(|slot| {
            slot.map_or_else(
                || Some(Stack::new()),
                |bytes| fastnbt::from_bytes(bytes).ok(),
            )
        })
        .collect::<Option<Vec<Stack>>>()
    else {
        return;
    };
    if proposed.len() != SLOTS || event.change.overflow().len() != 0 {
        return;
    }
    let (Some(saddle), Some(chest)) = (
        installed(&proposed[0], SADDLE),
        installed(&proposed[1], CHEST),
    ) else {
        return;
    };
    let world = event.change.world;
    entities.with_entity(world, event.change.inventory as i32, |mob| {
        let drops = with_attachment_lock(|| {
            let state = tamed(mob)?;
            let before = Cargo::load(mob)?;
            let cap = capacity(mob)?;
            if mob.flags() & ENTITY_ALIVE == 0
                || state.owner != event.change.player_uuid
                || !matches(mob, state, &before, event.change.inventory, event.context)
                || chest && (!saddle || cap == 0)
                || state.chest && !saddle
                || proposed[2 + cap..STATE_SLOT].iter().any(|s| !s.is_empty())
                || !state.chest && proposed[2..STATE_SLOT].iter().any(|s| !s.is_empty())
            {
                return None;
            }
            let mut after = before.clone();
            after.slots.clone_from_slice(&proposed[2..2 + MAX_CARGO]);
            let mut next = state;
            next.saddle = saddle;
            next.chest = chest;
            if next.saddle != state.saddle || next.chest != state.chest {
                after.revision = after.revision.wrapping_add(1);
            }
            let drops = if state.chest && !chest {
                std::mem::replace(&mut after.slots, vec![Stack::new(); MAX_CARGO])
            } else {
                Vec::new()
            };
            let transitioned = next.saddle != state.saddle || next.chest != state.chest;
            event
                .commit_external(|| {
                    if !after.save(mob) {
                        return false;
                    }
                    if next != state && !mobs.set_state(mob, &next.encode()) {
                        before.save(mob);
                        return false;
                    }
                    true
                })
                .then_some((drops, transitioned, state, next))
        });
        if let Some((drops, transitioned, before, after)) = drops {
            drop_stacks(world, mob, drops);
            if let (Some(effects), Some(view)) = (EFFECTS.get(), mob.view()) {
                for sound in attachment_sounds(before, after).into_iter().flatten() {
                    effects.play_sound(
                        world,
                        view.position,
                        sound,
                        moddedmc_api::effects::SOUND_NEUTRAL,
                        1.0,
                        1.0,
                    );
                }
            }
            if attachment_removals(before, after).0 {
                for passenger in mobs.passengers(mob) {
                    entities.with_entity(world, passenger, |rider| rider.stop_riding());
                }
            }
            if transitioned
                && let (Some(dimension), Some(uuid)) = (world.dimension_id(), mobs.uuid(mob))
            {
                HAS_REOPEN.store(true, std::sync::atomic::Ordering::Relaxed);
                REOPEN.lock().unwrap_or_else(PoisonError::into_inner).push((
                    event.change.player_uuid,
                    dimension,
                    uuid,
                ));
            }
        }
    });
}

fn attachment_removals(before: Tamed, after: Tamed) -> (bool, bool) {
    (before.saddle && !after.saddle, before.chest && !after.chest)
}

fn attachment_sounds(before: Tamed, after: Tamed) -> [Option<&'static str>; 2] {
    [
        (!before.saddle && after.saddle).then_some("minecraft:entity.horse.saddle"),
        (before.chest != after.chest).then_some("minecraft:entity.donkey.chest"),
    ]
}

pub(super) fn take_on_death(mob: Entity<'_>) -> Vec<Stack> {
    let Some(mut cargo) = Cargo::load(mob) else {
        return Vec::new();
    };
    let slots = std::mem::replace(&mut cargo.slots, vec![Stack::new(); MAX_CARGO]);
    cargo.revision = cargo.revision.wrapping_add(1);
    if cargo.save(mob) { slots } else { Vec::new() }
}

pub(super) fn drop_stacks(world: World<'_>, mob: Entity<'_>, stacks: Vec<Stack>) {
    let (Some(api), Some(view)) = (STACKS.get(), mob.view()) else {
        return;
    };
    for stack in stacks.iter().filter(|stack| !stack.is_empty()) {
        if let Ok(bytes) = fastnbt::to_bytes(stack) {
            api.spawn(world, view.position, [0.0; 3], &bytes);
        }
    }
}

#[cfg(test)]
mod presentation_tests {
    use super::*;

    #[test]
    fn equipment_slots_follow_the_species_chest_inventory() {
        let mut context = [0; 18];
        let saddle = fastnbt::to_bytes(&attachment(SADDLE)).unwrap();
        let chest = fastnbt::to_bytes(&attachment(CHEST)).unwrap();
        for (species, slots) in [
            ("raevyx", 0),
            ("varasuchus", 0),
            ("volitans", 0),
            ("atroxiia", 10),
            ("cindervane", 15),
            ("hakuguma", 15),
            ("stegonaut", 15),
            ("sylvestria", 15),
        ] {
            assert_eq!(
                equipment_capacity(&format!("saintsdragons:{species}")),
                Some(slots)
            );
            context[16] = slots as u8;
            context[17] = 0;
            assert!(accepts(&context, 0, &saddle));
            assert!(!accepts(&context, 1, &chest));
            context[17] = 1;
            assert!(!accepts(&context, 0, &saddle));
            assert_eq!(accepts(&context, 1, &chest), slots > 0);
        }
        assert_eq!(equipment_capacity("saintsdragons:ignivorus"), None);
        assert_eq!(equipment_capacity("saintsdragons:nulljaw"), None);
    }

    #[test]
    fn marker_preserves_identity_and_cargo_visibility() {
        let uuid = 0x000102030405060708090a0b0c0d0e0f_u128.to_be_bytes();
        for (capacity, chest, two, three) in
            [(10_u8, false, 0, 0), (10, true, 1, 0), (15, true, 0, 1)]
        {
            let mut bytes = [0_u8; 24];
            bytes[0] = 1;
            bytes[2] = 1;
            bytes[23] = u8::from(chest);
            let state = Tamed::decode(&bytes).unwrap();
            let mut context = [0_u8; 18];
            context[..16].copy_from_slice(&uuid);
            context[16] = capacity;
            context[17] = 1 | (u8::from(chest) << 1);
            let stacks = Cargo::default().stacks(state, 731, &context).unwrap();
            let marker: Stack = fastnbt::from_bytes(stacks[STATE_SLOT].as_ref().unwrap()).unwrap();
            let Value::Compound(components) = &marker["components"] else {
                panic!("missing components");
            };
            let Value::Compound(custom) = &components["minecraft:custom_data"] else {
                panic!("missing custom data");
            };
            let Value::Compound(data) = &custom["moddedmc:screen_state"] else {
                panic!("missing screen state");
            };
            assert_eq!(data["entity"], Value::Int(731));
            assert_eq!(
                data["uuid"],
                Value::String("000102030405060708090a0b0c0d0e0f".into())
            );
            assert_eq!(data["cargo_two_rows"], Value::Int(two));
            assert_eq!(data["cargo_three_rows"], Value::Int(three));
            assert_eq!(data["hide_cargo"], Value::Int(i32::from(!chest)));
            assert_eq!(
                data["hide_last_row"],
                Value::Int(i32::from(!chest || capacity < 15))
            );
            let reserved = access(&context)[STATE_SLOT];
            assert!(!reserved.take && !reserved.insert);
        }
    }
}
