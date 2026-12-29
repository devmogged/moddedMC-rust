//! Native tack and mount gestures for a 2.0.2 Candicorn.
use std::{collections::BTreeMap, sync::Mutex};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{self, EntityView},
    content::{self, World, WorldExtension},
    effects,
    entities::{self, Entity},
    equipment::{self, Slot},
    interaction::{UseMob, UseResult},
    mob_ai,
    mobs::{self, AttributeOperation},
    player_actions::{self, ACTION_HELD, ACTION_PRESSED},
    stacks,
};

const SADDLE: &str = "minecraft:saddle";
const SHEARS: &str = "minecraft:shears";
// Serialize the rare physical gesture so two players cannot both pay a saddle
// for the same empty slot. Don't take this lock on ordinary entity ticks.
static TACK: Mutex<()> = Mutex::new(());

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    mobs::require_storage()?;
    equipment::require()?.require_living_actions()?;
    mobs::require_lifecycle()?;
    player_actions::require()?;
    let effects = effects::require()?;
    effects.require_entity_sound()?;
    effects.require_game_events()?;
    content::require()?.require_extension(WorldExtension::CollisionShape)?;
    stacks::require()?.require_damage()
}

fn live_tack(mob: Entity<'_>) -> Option<Option<Vec<u8>>> {
    // This is the native equipment snapshot, not a second remembered saddle bit.
    // Only read it on an actual click. A read/parse refusal is not an empty slot.
    let raw = mobs::require_storage().ok()?.save(mob)?;
    let root: fastnbt::Value = fastnbt::from_bytes(&raw).ok()?;
    let Value::Compound(root) = root else {
        return None;
    };
    match root.get("equipment") {
        None => Some(None),
        Some(Value::Compound(installed)) => match installed.get("saddle") {
            None => Some(None),
            Some(Value::Compound(stored)) => match stored.get("id") {
                Some(Value::String(id)) if id == SADDLE => {
                    Some(Some(fastnbt::to_bytes(stored).ok()?))
                }
                Some(Value::String(id)) if id == "minecraft:air" => Some(None),
                _ => None,
            },
            _ => None,
        },
        Some(_) => None,
    }
}

pub(crate) fn interact(
    ctx: &mut UseMob<'_>,
    mob: Entity<'_>,
    player: Entity<'_>,
    item: &str,
    owner: Option<[u8; 16]>,
) -> Option<UseResult> {
    let registry = mobs::require().ok()?;
    let owner_click = owner.is_some_and(|uuid| registry.uuid(player) == Some(uuid));
    let eligible = owner.is_some()
        && mob.age().is_some_and(|age| age >= 0)
        && mob.flags() & moddedmc_api::abi::ENTITY_ALIVE != 0
        && mob.is_equine();
    if !eligible {
        return None;
    }
    if item != SADDLE && item != SHEARS && (ctx.sneaking || !owner_click) {
        return None;
    }

    let _tack = TACK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(saddle) = live_tack(mob) else {
        return Some(UseResult::Fail);
    };
    let Ok(equipment) = equipment::require() else {
        return Some(UseResult::Fail);
    };
    if item == SADDLE && saddle.is_none() {
        let Some(raw) = ctx.stack.read() else {
            return Some(UseResult::Fail);
        };
        let Ok(Value::Compound(mut stack)) = fastnbt::from_bytes(&raw) else {
            return Some(UseResult::Fail);
        };
        stack.insert("count".to_owned(), Value::Int(1));
        let Ok(raw) = fastnbt::to_bytes(&stack) else {
            return Some(UseResult::Fail);
        };
        if !equipment.set_living_equipment(mob, Slot::Saddle, Some(&raw), false) {
            return Some(UseResult::Fail);
        }
        if !ctx.creative {
            ctx.stack.shrink(1);
        }
        return Some(UseResult::Success);
    }
    if item == SHEARS
        && let Some(saddle) = saddle.as_ref()
    {
        if !owner_click {
            return Some(UseResult::Fail);
        }
        let worn = if ctx.creative {
            None
        } else {
            let (Some(raw), Ok(stacks)) = (ctx.stack.read(), stacks::require()) else {
                return Some(UseResult::Fail);
            };
            let Some(worn) = stacks.damage(&raw, 1) else {
                return Some(UseResult::Fail);
            };
            Some(worn)
        };
        if !equipment.set_living_equipment(mob, Slot::Saddle, None, false) {
            return Some(UseResult::Fail);
        }
        if worn.is_some_and(|next| !ctx.stack.write(&next)) {
            equipment.set_living_equipment(mob, Slot::Saddle, Some(saddle), false);
            return Some(UseResult::Fail);
        }
        // 2.0.2's paid shear emits GameEvent.SHEAR and the sheep shear cue in
        // the Players category. Do not emit either for a refused inventory edit.
        if let Some(view) = mob.view() {
            ctx.world
                .emit_game_event("minecraft:shear", view.position, Some(player.id()));
        }
        if let Ok(sound) = effects::require() {
            sound.play_entity_sound(
                ctx.world,
                mob.id(),
                "minecraft:entity.sheep.shear",
                effects::SOUND_PLAYERS,
                1.,
                1.,
            );
        }
        return Some(UseResult::Success);
    }
    if !ctx.sneaking && owner_click && saddle.is_some() {
        return Some(
            if registry.passengers(mob).is_empty()
                && player.vehicle().is_none()
                && player.start_riding(mob.id(), false)
            {
                UseResult::Success
            } else {
                UseResult::Fail
            },
        );
    }
    None
}

const CHARGE_KEY: &str = "alexscaves:candicorn_charge";
const RIDDEN_GAIT: &str = "alexscaves:candicorn_ridden_speed";
const CHARGE_START: &str = "alexscaves:candicorn_charge_start";
static DRIVES: Mutex<BTreeMap<i32, Ride>> = Mutex::new(BTreeMap::new());

#[derive(Clone, Copy)]
struct Ride {
    rider: i32,
    last_tick: u64,
    forward_ticks: u8,
    meter: f32,
    charge_ticks: u8,
    gait: f32,
    report: u8,
}

impl Ride {
    fn new(rider: i32, now: u64) -> Self {
        Self {
            rider,
            last_tick: now,
            forward_ticks: 0,
            meter: 0.,
            charge_ticks: 0,
            gait: f32::INFINITY,
            report: u8::MAX,
        }
    }

    fn begin_charge(&mut self) -> bool {
        // The actual client normally sends G only while running. The release
        // server checks the full meter, then its tick cancels a spent stationary
        // charge. Rejecting the packet instead would let that meter be reused.
        if self.meter < 1. || self.charge_ticks != 0 {
            return false;
        }
        self.meter = 0.;
        self.charge_ticks = 100;
        true
    }

    fn advance(&mut self, forward: bool, wall: bool) -> (f32, bool) {
        self.forward_ticks = if forward && !wall {
            self.forward_ticks.saturating_add(1)
        } else {
            0
        };
        let running = self.forward_ticks > 20;
        if !running {
            self.charge_ticks = 0;
        }
        let charging = self.charge_ticks > 0;
        self.charge_ticks = self.charge_ticks.saturating_sub(1);
        if running && !charging {
            self.meter = (self.meter + 0.005).min(1.);
        }
        let gait = if charging {
            0.50
        } else if running {
            0.25
        } else {
            -0.005 * f32::from(20_u8.saturating_sub(self.forward_ticks))
        };
        (gait, charging)
    }
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let invalid = |_| RegistrationError::InvalidDefinition;
    player_actions::require().map_err(invalid)?.add(
        registry,
        CHARGE_KEY,
        "Charge Candicorn",
        "key.keyboard.g",
        ACTION_PRESSED | ACTION_HELD,
        request_charge,
    )?;
    mobs::require_lifecycle().map_err(invalid)?.configure(
        registry,
        super::ID,
        0,
        Some(crate::mob_catalog::tick),
        None,
    )
}

fn actual_rider(world: World<'_>, mob: Entity<'_>) -> Option<(i32, i32, f32)> {
    let (registry, es) = (mobs::require().ok()?, entities::require().ok()?);
    let owner = registry.pet_owner(mob)?;
    let rider = *registry.passengers(mob).first()?;
    es.with_entity(world, rider, |player| {
        (registry.uuid(player) == Some(owner) && player.vehicle() == Some(mob.id()))
            .then(|| {
                Some((
                    rider,
                    registry.player_input(player)?,
                    player.view()?.head_yaw,
                ))
            })
            .flatten()
    })?
}

fn request_charge(world: World<'_>, player: Entity<'_>, _: &str, _: u8) {
    let (Some(vehicle), Ok(es), Ok(registry)) =
        (player.vehicle(), entities::require(), mobs::require())
    else {
        return;
    };
    es.with_entity(world, vehicle, |mob| {
        if registry.kind(mob) != Some(super::ID)
            || actual_rider(world, mob).is_none_or(|(rider, _, _)| rider != player.id())
        {
            return;
        }
        if let Some(ride) = DRIVES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get_mut(&vehicle)
            .filter(|ride| ride.rider == player.id())
        {
            ride.begin_charge();
        }
    });
}

fn touching_wall(world: World<'_>, mob: Entity<'_>, view: EntityView) -> bool {
    // The native horizontal collision is required; a nearby wall alone is not
    // enough. Intersect the original width+0.1 eye plane with loaded shapes.
    if mob.horizontal_collision() != Some(true) {
        return false;
    }
    let (Some(body), Some(eye)) = (mob.body(), mob.eye_height()) else {
        return true;
    };
    let half = (body.max[0] - body.min[0] + f64::from(0.1_f32)) * 0.5;
    let [x, y, z] = view.position;
    let min = [x - half, y + eye - 5e-7, z - half];
    let max = [x + half, y + eye + 5e-7, z + half];
    let from = Pos::from_coords(min);
    let to = Pos::from_coords(max);
    for bx in from.x..=to.x {
        for by in from.y..=to.y {
            for bz in from.z..=to.z {
                let Some(shapes) = world.collision_shape(Pos {
                    x: bx,
                    y: by,
                    z: bz,
                }) else {
                    return true;
                };
                let at = [f64::from(bx), f64::from(by), f64::from(bz)];
                if shapes.into_iter().any(|shape| {
                    (0..3).all(|i| at[i] + shape.min[i] < max[i] && at[i] + shape.max[i] > min[i])
                }) {
                    return true;
                }
            }
        }
    }
    false
}

pub(crate) fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(attributes), Some(view)) = (mobs::require_attribute_modifiers(), mob.view()) else {
        return;
    };
    let Some((rider, input, head_yaw)) = actual_rider(world, mob) else {
        let ended = DRIVES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&mob.id())
            .is_some();
        if ended {
            attributes.remove(mob, super::SPEED, RIDDEN_GAIT);
        }
        return;
    };
    let wall = touching_wall(world, mob, view);
    let forward = input & abi::PLAYER_INPUT_FORWARD != 0 && input & abi::PLAYER_INPUT_BACKWARD == 0;
    let now = moddedmc_api::tick_count();
    let (changed_gait, charging, started, report) = {
        let mut drives = DRIVES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !drives.contains_key(&mob.id()) {
            drives.retain(|_, drive| now.saturating_sub(drive.last_tick) < 40);
        }
        let drive = drives
            .entry(mob.id())
            .or_insert_with(|| Ride::new(rider, now));
        if drive.rider != rider || now.saturating_sub(drive.last_tick) >= 40 {
            *drive = Ride::new(rider, now);
        }
        drive.last_tick = now;
        let requested = drive.charge_ticks == 100;
        let (gait, charging) = drive.advance(forward, wall);
        let changed = (drive.gait != gait).then_some(gait);
        drive.gait = gait;
        let level = if drive.meter >= 1. {
            10
        } else {
            (drive.meter * 10.) as u8
        };
        let report = (drive.report != level).then_some(level);
        drive.report = level;
        (changed, charging, requested && charging, report)
    };
    if let Some(gait) = changed_gait {
        attributes.set(
            mob,
            super::SPEED,
            RIDDEN_GAIT,
            f64::from(gait),
            AttributeOperation::AddValue,
            false,
        );
    }
    if let Some(level) = report
        && let (Ok(es), Ok(registry)) = (entities::require(), mobs::require())
    {
        es.with_entity(world, rider, |player| {
            let label = if level == 10 {
                "Candicorn charge ready".to_owned()
            } else {
                format!("Candicorn charge: {}%", level * 10)
            };
            registry.message(player, &label, true);
        });
    }
    if started && let Ok(sound) = effects::require() {
        sound.play_entity_sound(
            world,
            mob.id(),
            CHARGE_START,
            effects::SOUND_NEUTRAL,
            1.,
            1.,
        );
    }
    if charging {
        strike_in_front(world, mob, view, rider, head_yaw);
    }
}

fn strike_in_front(world: World<'_>, mob: Entity<'_>, view: EntityView, rider: i32, yaw: f32) {
    let (Ok(ai), Ok(es), Ok(registry), Some(body)) = (
        mob_ai::require(),
        entities::require(),
        mobs::require(),
        mob.body(),
    ) else {
        return;
    };
    // 2.0.2 updates ChargeYaw from this rider's head every active tick. Never
    // run the unmounted target-following impulse on the mounted path.
    let radians = yaw.to_radians();
    let [x, y, z] = view.position;
    let nose = [
        x - f64::from(radians.sin()),
        y,
        z + f64::from(radians.cos()),
    ];
    let owner = registry.pet_owner(mob);
    for target in es.entities_matching(
        world,
        body.min.map(|p| p - 3.5),
        body.max.map(|p| p + 3.5),
        mob.id(),
        abi::ENTITY_NON_LIVING,
    ) {
        if target == rider {
            continue;
        }
        es.with_entity(world, target, |other| {
            if other.flags() & (abi::ENTITY_ALIVE | abi::ENTITY_NON_LIVING) != abi::ENTITY_ALIVE
                || owner.is_some_and(|uuid| registry.uuid(other) == Some(uuid))
                || registry.allied(mob, other)
                || crate::mob_catalog::logical_entity_id(other) == super::ID
                || matches!(registry.game_mode(other), Some(1 | 3))
            {
                return;
            }
            if let Some(pose) = other.view() {
                let delta = super::difference(pose.position, nose);
                if let Some(amount) = super::charge_damage(super::length2(delta)) {
                    ai.attack(world, mob, target, amount);
                    registry.projectile_knockback(other, 2., [delta[0], delta[2]], None);
                }
            }
        });
    }
}
