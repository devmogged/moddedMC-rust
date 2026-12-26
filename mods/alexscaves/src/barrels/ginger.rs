//! Native ground-item collection, Gingerbarrel payment and oven-member expiry from Caves 2.0.2.
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Mutex, OnceLock, PoisonError},
};

use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry, abi,
    content::{EntitySnapshot, World},
    entities::{self, Entity},
    equipment, inventory_menu,
    mob_ai::{self, Goal, StatefulGoal, goal_control},
    mobs,
    player_transactions::BlockEntityEdit,
    stacks, tags, world_points,
};

use super::{GINGER_SLOTS, Inventory, Nbt, barrel, prepare};
use crate::confection_oven::{self, DeliveryRole};

const BARREL: &str = "alexscaves:gingerbarrel";
const TAG: &str = "alexscaves:gingerbread_man_steals";
const ARMOR: [&str; 4] = [
    "alexscaves:gingerbread_boots",
    "alexscaves:gingerbread_leggings",
    "alexscaves:gingerbread_chestplate",
    "alexscaves:gingerbread_helmet",
];
const KIND: &str = crate::confection_oven::MAN;
static STATES: OnceLock<Vec<u32>> = OnceLock::new();

#[derive(Clone, Copy)]
enum Delivery {
    Pickup(i32),
    Deposit(Pos, u64),
    Expire,
}

type Ready = BTreeMap<(&'static str, [u8; 16]), Delivery>;
static READY: Mutex<Ready> = Mutex::new(BTreeMap::new());

fn queue(world: World<'_>, mob: Entity<'_>, delivery: Delivery) {
    let (Some(dimension), Some(uuid)) = (
        world.dimension_id(),
        mobs::require().ok().and_then(|api| api.uuid(mob)),
    ) else {
        return;
    };
    let mut ready = READY.lock().unwrap_or_else(PoisonError::into_inner);
    let key = (dimension, uuid);
    let has_space = ready.len() < 512;
    if let Some(current) = ready.get_mut(&key) {
        // A native lifetime reaching expiry wins over its previously queued goal.
        if matches!(delivery, Delivery::Expire)
            || (has_space && !matches!(current, Delivery::Expire))
        {
            *current = delivery;
        }
    } else if has_space {
        ready.insert(key, delivery);
    }
}

pub(crate) fn queue_expiry(world: World<'_>, mob: Entity<'_>) {
    queue(world, mob, Delivery::Expire);
}

// Like the bear's paid result, this runs outside the native goal's shared
// entity fence, so the checked pickup/deposit can own an exclusive mutation.
pub(crate) fn publish_ready(world: World<'_>) {
    let Some(dimension) = world.dimension_id() else {
        return;
    };
    let ready = {
        let mut queue = READY.lock().unwrap_or_else(PoisonError::into_inner);
        let mut ready = Vec::new();
        queue.retain(|(owner, uuid), delivery| {
            if *owner == dimension {
                ready.push((*uuid, *delivery));
                false
            } else {
                true
            }
        });
        ready
    };
    if ready.is_empty() {
        return;
    }
    let (Ok(api), Ok(mobs)) = (entities::require(), mobs::require()) else {
        return;
    };
    for (uuid, delivery) in ready {
        if let Some(id) = mobs.by_uuid(world, &uuid) {
            api.with_entity(world, id, |mob| {
                if mobs.kind(mob) == Some(KIND) {
                    match delivery {
                        Delivery::Expire => {
                            confection_oven::expire(world, mob);
                        }
                        Delivery::Pickup(id) if available(mob) => {
                            pick_up(world, mob, id);
                        }
                        Delivery::Deposit(at, token) if available(mob) => {
                            settle(world, mob, at, token);
                        }
                        _ => {}
                    }
                }
            });
        }
    }
}

fn pick_up(world: World<'_>, mob: Entity<'_>, id: i32) -> Option<()> {
    if occupied(mob).is_some() {
        return None;
    }
    let role = confection_oven::delivery_role(mob)?;
    let stacks = stacks::require().ok()?;
    entities::require().ok()?.with_entity(world, id, |item| {
        let raw = stacks.entity_stack(item)?;
        let picked = match &role {
            DeliveryRole::Resident => {
                eligible(&raw, false)?;
                inventory_menu::require_managed_mob_delivery()
                    .ok()?
                    .pick_up_one(world, mob, item, &raw)
            }
            DeliveryRole::Oven(state) => {
                eligible(&raw, true)?;
                inventory_menu::require_managed_mob_custody()
                    .ok()?
                    .pick_up_mature_one(world, mob, item, &raw, confection_oven::ACTOR, state)
            }
            DeliveryRole::Expired => false,
        };
        if !picked {
            return None;
        }
        let _ = equipment::require().map(|gear| gear.swing_living_arm(mob, false));
        Some(())
    })?
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    if inventory_menu::require_managed_mob_delivery().is_err() {
        return Ok(());
    }
    let missing = |_| RegistrationError::InvalidDefinition;
    let goals = mob_ai::require_stateful_goals().map_err(missing)?;
    let controls = goal_control::MOVE | goal_control::LOOK;
    goals.add::<Pickup>(
        reg,
        &Goal {
            kind: KIND,
            key: 0x6769_6e67_6572_7069,
            priority: 5,
            controls,
        },
    )?;
    goals.add::<Deposit>(
        reg,
        &Goal {
            kind: KIND,
            key: 0x6769_6e67_6572_6465,
            priority: 6,
            controls,
        },
    )
}

fn occupied(mob: Entity<'_>) -> Option<Vec<u8>> {
    equipment::require().ok()?.living_held_stack(mob, false)
}

fn delivery_oven(mob: Entity<'_>) -> Option<bool> {
    match confection_oven::delivery_role(mob)? {
        DeliveryRole::Resident => Some(false),
        DeliveryRole::Oven(_) => Some(true),
        DeliveryRole::Expired => None,
    }
}

fn available(mob: Entity<'_>) -> bool {
    mob.flags() & abi::ENTITY_ALIVE != 0
        && delivery_oven(mob).is_some()
        && mob_ai::require().is_ok_and(|ai| ai.target(mob).is_none())
}

fn name(item: &Nbt) -> Option<&str> {
    match item.get("id")? {
        Value::String(id) => Some(id),
        _ => None,
    }
}

fn tagged(item: &Nbt) -> bool {
    name(item).is_some_and(|id| tags::require().is_ok_and(|t| t.contains("item", TAG, id)))
}

fn eligible(raw: &[u8], oven: bool) -> Option<Nbt> {
    let item = fastnbt::from_bytes(raw).ok()?;
    (if oven {
        name(&item).is_some()
    } else {
        tagged(&item)
    })
    .then_some(crate::workstations::normalize_stack(item))
}

fn eligible_ground(world: World<'_>, item: Entity<'_>, raw: &[u8], oven: bool) -> Option<Nbt> {
    if oven
        && !inventory_menu::require_managed_mob_custody()
            .ok()?
            .mature_item(world, item)
    {
        return None;
    }
    eligible(raw, oven)
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum()
}

#[derive(Default)]
struct Pickup {
    target: Option<i32>,
    next: i64,
}

impl StatefulGoal for Pickup {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Some(now), Some(view), Ok(ground), Ok(entities), Ok(stacks)) = (
            world.game_time(),
            mob.view(),
            stacks::require_ground_entities(),
            entities::require(),
            stacks::require(),
        ) else {
            return false;
        };
        if now < self.next || !available(mob) || occupied(mob).is_some() {
            return false;
        }
        let Some(oven) = delivery_oven(mob) else {
            return false;
        };
        // Released mature targets probe on the world’s ten-tick gate.
        self.next = now.saturating_add(10 - now.rem_euclid(10));
        let [x, y, z] = view.position.map(|v| v + 0.5);
        self.target = ground
            .query(
                world,
                [x - 10., y - 10., z - 10.],
                [x + 10., y + 10., z + 10.],
                false,
            )
            .into_iter()
            .filter_map(|id| {
                entities
                    .with_entity(world, id, |item| {
                        eligible_ground(world, item, &stacks.entity_stack(item)?, oven)?;
                        Some((id, distance(view.position, item.view()?.position)))
                    })
                    .flatten()
            })
            .min_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)))
            .map(|(id, _)| id);
        self.target.is_some()
    }

    fn should_continue(&mut self, _: World<'_>, mob: Entity<'_>) -> bool {
        self.target.is_some() && available(mob) && occupied(mob).is_none()
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some(id), Some(view), Ok(stacks), Ok(entities), Ok(ai)) = (
            self.target,
            mob.view(),
            stacks::require(),
            entities::require(),
            mob_ai::require(),
        ) else {
            return;
        };
        let Some(oven) = delivery_oven(mob) else {
            self.target = None;
            return;
        };
        let action = entities.with_entity(world, id, |item| {
            let at = item.view()?.position;
            let raw = stacks.entity_stack(item)?;
            eligible_ground(world, item, &raw, oven)?;
            let d = distance(at, view.position);
            if d > 400. {
                return None;
            }
            ai.look_at(mob, at);
            if d < 3. {
                ai.stop(mob);
                queue(world, mob, Delivery::Pickup(id));
                return None;
            } else if !ai.navigating(mob) {
                ai.walk_to(mob, at, 1.);
            }
            Some(())
        });
        if action.flatten().is_none() {
            self.target = None;
        }
    }

    fn stop(&mut self, _: World<'_>, mob: Entity<'_>) {
        self.target = None;
        let _ = mob_ai::require().map(|ai| ai.stop(mob));
    }
}

fn snapshot(world: World<'_>, at: Pos) -> Option<EntitySnapshot> {
    let cell = world.entity_snapshot(at)?;
    (barrel(cell.state)?.id == BARREL).then_some(cell)
}

fn ready(world: World<'_>, at: Pos, item: &Nbt) -> Option<u64> {
    let cell = snapshot(world, at)?;
    let inventory = prepare(world, None, at, &cell, barrel(cell.state)?)?;
    inventory
        .slots
        .iter()
        .any(|slot| fits(slot.as_ref(), item))
        .then_some(cell.incarnation)
}

fn fits(existing: Option<&Nbt>, input: &Nbt) -> bool {
    let Some(existing) = existing else {
        return true;
    };
    let (Some(Value::Int(a)), Some(Value::Int(b))) = (existing.get("count"), input.get("count"))
    else {
        return false;
    };
    if name(existing) != name(input) || existing.get("components") != input.get("components") {
        return false;
    }
    fastnbt::to_bytes(existing)
        .ok()
        .and_then(|bytes| stacks::require().ok()?.info(&bytes))
        .is_some_and(|info| {
            u32::try_from(a.saturating_add(*b)).is_ok_and(|count| count <= info.max_count)
        })
}

fn insert(slots: &mut [Option<Nbt>], item: Nbt) -> Option<Nbt> {
    for slot in slots {
        if !fits(slot.as_ref(), &item) {
            continue;
        }
        if let Some(existing) = slot {
            if let (Some(Value::Int(count)), Some(Value::Int(input))) =
                (existing.get_mut("count"), item.get("count"))
            {
                *count += input;
            }
        } else {
            *slot = Some(item);
        }
        return None;
    }
    Some(item)
}

fn armor(slots: &mut [Option<Nbt>], random: impl FnOnce() -> Option<f32>) -> Option<Option<Nbt>> {
    let unique = slots
        .iter()
        .flatten()
        .filter(|item| tagged(item))
        .filter_map(name)
        .collect::<BTreeSet<_>>();
    if unique.len() != 9 {
        return Some(None);
    }
    let roll = random()?;
    let index = [0.25, 0.5, 0.75]
        .into_iter()
        .filter(|&threshold| roll >= threshold)
        .count();
    for slot in slots.iter_mut() {
        let item = slot.as_mut().filter(|item| tagged(item))?;
        let Some(Value::Int(count)) = item.get_mut("count") else {
            return None;
        };
        if *count < 1 {
            return None;
        }
        *count -= 1;
        if *count == 0 {
            *slot = None;
        }
    }
    Some(insert(
        slots,
        Nbt::from([
            ("id".into(), Value::String(ARMOR[index].into())),
            ("count".into(), Value::Int(1)),
        ]),
    ))
}

fn settle(world: World<'_>, mob: Entity<'_>, at: Pos, token: u64) -> Option<bool> {
    let cell = snapshot(world, at)?;
    if cell.incarnation != token {
        return None;
    }
    let raw = occupied(mob)?;
    let mut inventory = Inventory::load(&cell.nbt, GINGER_SLOTS)?;
    if inventory.nbt.contains_key("LootTable") {
        return None;
    }
    let oven = delivery_oven(mob)?;
    if insert(&mut inventory.slots, eligible(&raw, oven)?).is_some() {
        return None;
    }
    let remainder = if oven {
        None
    } else {
        armor(&mut inventory.slots, || mob.combat_random_float())?
            .as_ref()
            .map(fastnbt::to_bytes)
            .transpose()
            .ok()?
    };
    Some(
        inventory_menu::require_managed_mob_delivery()
            .ok()?
            .settle_cell(
                world,
                mob,
                &raw,
                remainder.as_deref(),
                BlockEntityEdit {
                    position: at,
                    expected: &cell,
                    replacement: &inventory.bytes()?,
                },
            ),
    )
}

#[derive(Default)]
struct Deposit {
    next: i64,
    until: i64,
    remembered: Option<Pos>,
    target: Option<(Pos, u64)>,
    reached: Option<i64>,
    lid: bool,
}

fn seek(world: World<'_>, origin: Pos, item: &Nbt) -> Option<(Pos, u64)> {
    let states = STATES.get_or_init(|| {
        let content = crate::CONTENT.get().expect("registered Gingerbarrel");
        ["down", "up", "north", "south", "west", "east"]
            .into_iter()
            .flat_map(|face| {
                [false, true].into_iter().filter_map(move |open| {
                    content.state(&format!("{BARREL}[facing={face},open={open}]"))
                })
            })
            .collect()
    });
    let mut nearby = world_points::require()
        .ok()?
        .match_loaded_blocks(world, origin, 32, states, 256)?;
    nearby.sort_by(|a, b| {
        distance(origin.center(), a.pos.center())
            .total_cmp(&distance(origin.center(), b.pos.center()))
    });
    nearby
        .into_iter()
        .find_map(|cell| ready(world, cell.pos, item).map(|id| (cell.pos, id)))
}

fn lid(world: World<'_>, at: Pos, token: u64, open: bool) -> bool {
    let Some(cell) = snapshot(world, at).filter(|cell| cell.incarnation == token) else {
        return false;
    };
    let Some(content) = crate::CONTENT.get() else {
        return false;
    };
    let Some(state) = content.describe_state(cell.state) else {
        return false;
    };
    let (old, new) = if open {
        ("open=false", "open=true")
    } else {
        ("open=true", "open=false")
    };
    state.contains(old)
        && content
            .state(&state.replace(old, new))
            .is_some_and(|target| world.compare_state(at, cell.state, target))
}

impl StatefulGoal for Deposit {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Some(now), Some(view)) = (world.game_time(), mob.view()) else {
            return false;
        };
        if now < self.next || !available(mob) {
            return false;
        }
        let Some(oven) = delivery_oven(mob) else {
            return false;
        };
        let Some(item) = occupied(mob).and_then(|raw| eligible(&raw, oven)) else {
            return false;
        };
        self.next = now.saturating_add(20 + i64::from(mob.combat_random_int(30).unwrap_or(0)));
        let origin = Pos::from_coords(view.position);
        self.target = self
            .remembered
            .filter(|pos| distance(origin.center(), pos.center()) <= 1024.)
            .and_then(|pos| ready(world, pos, &item).map(|id| (pos, id)));
        if self.target.is_some() {
            self.next = now.saturating_add(10);
        } else {
            self.target = seek(world, origin, &item);
        }
        self.until = now.saturating_add(600);
        self.target.is_some()
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        self.target
            .is_some_and(|(at, id)| snapshot(world, at).is_some_and(|b| b.incarnation == id))
            && world.game_time().is_some_and(|now| now < self.until)
            && available(mob)
            && occupied(mob).is_some()
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some((at, id)), Some(now), Some(view), Ok(ai)) = (
            self.target,
            world.game_time(),
            mob.view(),
            mob_ai::require(),
        ) else {
            return;
        };
        let [x, _, z] = at.center();
        let feet = [x, f64::from(at.y), z];
        let d = distance(feet, view.position);
        if d < 64. {
            ai.look_at(mob, at.center());
        }
        if d > 2.25 {
            if !ai.navigating(mob) {
                ai.walk_to(mob, feet, 1.);
            }
            return;
        }
        ai.stop(mob);
        self.remembered = Some(at);
        let elapsed = now.saturating_sub(*self.reached.get_or_insert(now)) + 1;
        if elapsed < 5 {
            let _ = equipment::require().map(|gear| gear.swing_living_arm(mob, false));
        } else if (6..12).contains(&elapsed) && !self.lid {
            self.lid = lid(world, at, id, true);
        } else if elapsed >= 12 {
            queue(world, mob, Delivery::Deposit(at, id));
            self.stop(world, mob);
        }
    }

    fn stop(&mut self, world: World<'_>, mob: Entity<'_>) {
        if let Some((at, id)) = self.target.take()
            && self.lid
        {
            lid(world, at, id, false);
        }
        self.lid = false;
        self.reached = None;
        let _ = mob_ai::require().map(|ai| ai.stop(mob));
    }
}
