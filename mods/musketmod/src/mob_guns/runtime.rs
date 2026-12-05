use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

use fastnbt::{ByteArray, Value};
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::{self, World, WorldExtension},
    entities::{self, Entities, EntitiesExtension, Entity},
    equipment::{self, Equipment, Slot, SpawnRandom, vanilla_spawn_reason},
    mob_ai::{self, MobAi, MobAiExtension, goal_control, goal_phase},
    tick_count,
};

use super::{Difficulty, Goal, GunAction, GunMob, Movement, Tick, Vec3, aim_at};
use crate::{LOADED, ReloadState, ballistics, gun, projectiles, reload, reload_cue, reload_state};

const KINDS: &[(&str, GunMob)] = &[
    ("minecraft:pillager", GunMob::Pillager),
    ("minecraft:skeleton", GunMob::Skeleton),
    ("minecraft:stray", GunMob::Skeleton),
    ("minecraft:bogged", GunMob::Skeleton),
    ("minecraft:parched", GunMob::Skeleton),
    ("minecraft:wither_skeleton", GunMob::Skeleton),
];

struct Host {
    equipment: Equipment,
    ai: MobAi,
    entities: Entities,
}

struct Reloading {
    start: u64,
    hand: bool,
    item: String,
    stack: Value,
}

impl Reloading {
    fn matches(&self, hand: Option<bool>, gun: &HeldGun) -> bool {
        hand == Some(self.hand) && gun.hand == self.hand && gun.saved == self.stack
    }

    fn owns_use(&self, equipment: Equipment, mob: Entity<'_>) -> bool {
        equipment
            .living_use_state(mob)
            .and_then(|state| state.main_hand)
            == Some(self.hand)
            && equipment.living_held_item(mob, self.hand).as_deref() == Some(self.item.as_str())
    }
}

struct Active {
    goal: Goal,
    seed: u64,
    reload: Option<Reloading>,
}

static HOST: OnceLock<Host> = OnceLock::new();
static ACTIVE: LazyLock<Mutex<HashMap<i32, Active>>> = LazyLock::new(Mutex::default);

pub(crate) fn start() -> Result<(), InterfaceUnavailable> {
    let equipment = equipment::require()?;
    equipment.require_living_hands()?;
    equipment.require_living_actions()?;
    equipment.require_spawn_equipment()?;
    equipment.require_vanilla_spawn()?;
    let ai = mob_ai::require()?;
    ai.require_extension(MobAiExtension::VanillaGoals)?;
    content::require()?.require_extension(WorldExtension::MobWorldQueries)?;
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::CollisionBox)?;
    let _ = HOST.set(Host {
        equipment,
        ai,
        entities,
    });
    Ok(())
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let host = HOST.get().ok_or(RegistrationError::InvalidDefinition)?;
    host.ai.on_goal(run)?;
    for &(kind, species) in KINDS {
        host.equipment.on_vanilla_spawn(reg, kind, equip_spawn)?;
        host.ai.add_vanilla_goal(
            reg,
            &mob_ai::Goal {
                kind,
                key: match species {
                    GunMob::Pillager => 0,
                    GunMob::Skeleton => 1,
                },
                priority: match species {
                    GunMob::Pillager => 3,
                    GunMob::Skeleton => 4,
                },
                controls: goal_control::MOVE | goal_control::LOOK,
            },
        )?;
    }
    Ok(())
}

fn rolls_spawn_equipment(reason: u32) -> bool {
    !matches!(
        reason,
        vanilla_spawn_reason::LOAD
            | vanilla_spawn_reason::DIMENSION_TRAVEL
            | vanilla_spawn_reason::CONVERSION
    )
}

fn equip_spawn(world: World<'_>, entity: Entity<'_>, reason: u32, mut random: SpawnRandom<'_>) {
    if !rolls_spawn_equipment(reason) {
        return;
    }
    let Some(host) = HOST.get() else { return };
    let species = if entity.type_id().trim_start_matches("minecraft:") == "pillager" {
        GunMob::Pillager
    } else {
        GunMob::Skeleton
    };
    let difficulty = match world.difficulty() {
        Some(content::Difficulty::Peaceful) => Difficulty::Peaceful,
        Some(content::Difficulty::Easy) => Difficulty::Easy,
        Some(content::Difficulty::Normal) => Difficulty::Normal,
        Some(content::Difficulty::Hard) => Difficulty::Hard,
        None => return,
    };
    if let Some(table) = species.spawn_weapon_table(difficulty, || random.next_f32())
        && let Some(stack) = host.equipment.roll_spawn_equipment(world, entity, table)
    {
        let _ = host
            .equipment
            .set_living_equipment(entity, Slot::MainHand, Some(&stack), false);
    }
}

struct HeldGun {
    hand: bool,
    slot: Slot,
    saved: Value,
    profile: ballistics::Profile,
    item: String,
    loaded: bool,
}

impl HeldGun {
    fn read(equipment: Equipment, mob: Entity<'_>) -> Option<Self> {
        for (hand, slot) in [(true, Slot::MainHand), (false, Slot::OffHand)] {
            let Some(id) = equipment.living_held_item(mob, hand) else {
                continue;
            };
            let Some(entry) = gun(&id) else { continue };
            if !hand && entry.4 {
                return None;
            }
            let bytes = equipment.living_held_stack(mob, hand)?;
            let saved = fastnbt::from_bytes::<Value>(&bytes).ok()?;
            let loaded = match rifle_state(&saved)? {
                ReloadState::Loaded => true,
                ReloadState::Loading(_) => false,
                ReloadState::Corrupt => return None,
            };
            return Some(Self {
                hand,
                slot,
                saved,
                profile: ballistics::profile(&id)?,
                item: id,
                loaded,
            });
        }
        None
    }
}

fn rifle_state(saved: &Value) -> Option<ReloadState> {
    let Value::Compound(stack) = saved else {
        return None;
    };
    let Some(components) = stack.get("components") else {
        return Some(reload_state(None));
    };
    let Value::Compound(components) = components else {
        return None;
    };
    let Some(data) = components.get("minecraft:custom_data") else {
        return Some(reload_state(None));
    };
    let Value::Compound(data) = data else {
        return None;
    };
    match data.get("moddedmc:data") {
        None => Some(reload_state(None)),
        Some(Value::ByteArray(bytes)) => {
            let bytes: Vec<u8> = bytes.iter().map(|byte| byte.cast_unsigned()).collect();
            Some(reload_state(Some(&bytes)))
        }
        _ => None,
    }
}

fn with_loaded(mut saved: Value, loaded: bool) -> Option<Vec<u8>> {
    let Value::Compound(stack) = &mut saved else {
        return None;
    };
    let Value::Compound(components) = stack
        .entry("components".into())
        .or_insert_with(|| Value::Compound(HashMap::new()))
    else {
        return None;
    };
    let Value::Compound(data) = components
        .entry("minecraft:custom_data".into())
        .or_insert_with(|| Value::Compound(HashMap::new()))
    else {
        return None;
    };
    if loaded {
        data.insert(
            "moddedmc:data".into(),
            Value::ByteArray(ByteArray::new(vec![LOADED.cast_signed()])),
        );
    } else {
        data.remove("moddedmc:data");
        if data.is_empty() {
            components.remove("minecraft:custom_data");
        }
        if components.is_empty() {
            stack.remove("components");
        }
    }
    fastnbt::to_bytes(&saved).ok()
}

fn run(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let Some(host) = HOST.get() else { return false };
    let id = mob.id();
    let species = if key == 0 {
        GunMob::Pillager
    } else {
        GunMob::Skeleton
    };
    if phase == goal_phase::STOP {
        let active = ACTIVE
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&id);
        if active
            .and_then(|active| active.reload)
            .is_some_and(|reload| reload.owns_use(host.equipment, mob))
        {
            let _ = host.equipment.stop_living_use(mob);
        }
        let _ = host.ai.set_aggressive(mob, false);
        let _ = host.ai.set_target(world, mob, None);
        host.ai.stop(mob);
        return false;
    }
    let Some(mut gun) =
        HeldGun::read(host.equipment, mob).filter(|_| projectiles::can_use(world, mob, false))
    else {
        return false;
    };
    let target = host.ai.target(mob);
    let target_alive = target.is_some_and(|target| {
        host.entities
            .with_entity(world, target, |target| target.is_attackable())
            .flatten()
            .unwrap_or(false)
    });
    match phase {
        goal_phase::CAN_START => target_alive,
        goal_phase::CONTINUE => {
            target_alive || (species == GunMob::Skeleton && host.ai.navigating(mob))
        }
        goal_phase::START => {
            if species == GunMob::Skeleton {
                let _ = host.ai.set_aggressive(mob, true);
            }
            ACTIVE
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(
                    id,
                    Active {
                        goal: Goal::new(species),
                        seed: (id as u64).rotate_left(32) ^ tick_count(),
                        reload: None,
                    },
                );
            false
        }
        goal_phase::TICK => {
            let active = ACTIVE
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&id);
            if let Some(mut active) = active {
                // Upstream runs the base reload tick even if the skeleton
                // continues navigating after losing its target.
                advance_reload(host, world, mob, &mut gun, &mut active);
                if let Some(target) = target.filter(|_| target_alive) {
                    host.entities.with_entity(world, target, |target| {
                        tick(host, world, mob, target, gun, &mut active)
                    });
                }
                ACTIVE
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert(id, active);
            }
            false
        }
        _ => false,
    }
}

fn advance_reload(
    host: &Host,
    world: World<'_>,
    mob: Entity<'_>,
    gun: &mut HeldGun,
    active: &mut Active,
) {
    let now = tick_count();
    let hand = host
        .equipment
        .living_use_state(mob)
        .and_then(|state| state.main_hand);
    if let Some(reload) = active.reload.as_ref() {
        if !reload.matches(hand, gun) {
            if reload.owns_use(host.equipment, mob) {
                let _ = host.equipment.stop_living_use(mob);
            }
            active.reload = None;
        } else {
            let elapsed = u16::try_from(now.saturating_sub(reload.start)).unwrap_or(u16::MAX);
            // GunItem.onUseTick calculates the duration anew on every tick.
            // Keep the active hand alive when the live Quick Charge setting
            // lengthens a reload, and complete early when it shortens one.
            let timing = reload::Timing::for_quick_charge(reload::enchantment_level(
                &gun.saved,
                "minecraft:quick_charge",
            ));
            if elapsed >= timing.total_ticks() {
                if let Some(loaded) = with_loaded(gun.saved.clone(), true)
                    && host
                        .equipment
                        .set_living_equipment(mob, gun.slot, Some(&loaded), false)
                {
                    gun.loaded = true;
                    projectiles::reload_sound(world, mob, crate::ReloadCue::Ready);
                    let _ = host.equipment.stop_living_use(mob);
                    active.reload = None;
                    active.goal.on_ready(
                        world.difficulty() == Some(content::Difficulty::Hard),
                        (20.0 * ballistics::random_unit(&mut active.seed)) as u8,
                    );
                }
            } else if let Some(cue) =
                reload_cue(1, u16::from(timing.stages), timing.stage_ticks, elapsed)
            {
                projectiles::reload_sound(world, mob, cue);
            }
        }
    }
}

fn tick(
    host: &Host,
    world: World<'_>,
    mob: Entity<'_>,
    target: Entity<'_>,
    gun: HeldGun,
    active: &mut Active,
) {
    let (Some(shooter), Some(victim), Some(body), Some(eye_height), Some(shooter_eye)) = (
        mob.view(),
        target.view(),
        target.body(),
        target.eye_height(),
        mob.eye_height(),
    ) else {
        return;
    };
    let mut target_eyes = victim.position;
    target_eyes[1] += eye_height;
    let distance = Vec3(std::array::from_fn(|axis| {
        shooter.position[axis] - victim.position[axis]
    }))
    .length();
    let now = tick_count();
    let hand = host
        .equipment
        .living_use_state(mob)
        .and_then(|state| state.main_hand);
    // RangedGunAttackGoal.isLoading observes any active use, while only our
    // own reload may be released by the gun goal. A ready gun in the other
    // hand remains ready, even if a different item is being used.
    let using_item = hand.is_some();
    let using_gun = active
        .reload
        .as_ref()
        .is_some_and(|reload| reload.matches(hand, &gun));
    let decision = active.goal.tick(Tick {
        distance: distance as f32,
        visible: host.ai.can_see(mob, target),
        loaded: gun.loaded,
        ready: gun.loaded && !using_gun,
        using_item,
        using_gun,
        hard: world.difficulty() == Some(content::Difficulty::Hard),
        path_delay: 20 + (21.0 * ballistics::random_unit(&mut active.seed)) as u16,
        ready_delay_roll: (20.0 * ballistics::random_unit(&mut active.seed)) as u8,
        turn_roll: ballistics::random_unit(&mut active.seed) as f32,
        reverse_roll: ballistics::random_unit(&mut active.seed) as f32,
    });
    if decision.release_use {
        let _ = host.equipment.stop_living_use(mob);
        active.reload = None;
    }
    let _ = host.ai.look_at(mob, target_eyes);
    match decision.movement {
        Movement::Keep => {}
        Movement::Stop => host.ai.stop(mob),
        Movement::Approach(speed) => {
            let _ = host.ai.walk_to(mob, victim.position, speed);
        }
        Movement::Strafe { forward, sideways } => {
            host.ai.stop(mob);
            let _ = host.ai.strafe(mob, forward, sideways);
        }
    }
    match decision.action {
        GunAction::None => {}
        GunAction::Reload => {
            if hand.is_none()
                && host
                    .equipment
                    .start_living_use(mob, gun.hand, reload::USE_DURATION_TICKS as i32)
            {
                active.reload = Some(Reloading {
                    start: now,
                    hand: gun.hand,
                    item: gun.item,
                    stack: gun.saved,
                });
            }
        }
        GunAction::Fire { uniform_spread } => {
            let mut origin = shooter.position;
            origin[1] += shooter_eye;
            let Some(direction) = aim_at(
                Vec3(origin),
                Vec3(victim.position),
                target_eyes[1],
                (body.min[1] + body.max[1]) * 0.5,
                distance,
                gun.profile,
            )
            .and_then(|aim| {
                ballistics::uniform_spread(aim, f64::from(uniform_spread), &mut active.seed)
            }) else {
                return;
            };
            let shot = projectiles::Shot {
                direction,
                item: &gun.item,
                profile: gun.profile,
                power: reload::enchantment_level(&gun.saved, "minecraft:power"),
                flame: reload::enchantment_level(&gun.saved, "minecraft:flame") > 0,
            };
            if let Some(unloaded) = with_loaded(gun.saved, false) {
                // GunItem.mobUse clears the loaded flag but does not damage
                // the gun or swing the mob's arm.
                let _ = projectiles::fire_with(world, mob, shot, || {
                    host.equipment
                        .set_living_equipment(mob, gun.slot, Some(&unloaded), false)
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn existing_equipment_is_not_rerolled_on_transfer_or_conversion() {
        for reason in [
            vanilla_spawn_reason::LOAD,
            vanilla_spawn_reason::DIMENSION_TRAVEL,
            vanilla_spawn_reason::CONVERSION,
        ] {
            assert!(!rolls_spawn_equipment(reason));
        }
        for reason in [
            vanilla_spawn_reason::NATURAL,
            vanilla_spawn_reason::STRUCTURE,
            vanilla_spawn_reason::PATROL,
            vanilla_spawn_reason::SPAWN_ITEM_USE,
            vanilla_spawn_reason::COMMAND,
        ] {
            assert!(rolls_spawn_equipment(reason));
        }
    }

    #[test]
    fn mob_loading_updates_only_the_shared_gun_state() {
        let original = Value::Compound(HashMap::from([
            ("id".into(), Value::String("musketmod:musket".into())),
            ("count".into(), Value::Int(1)),
            (
                "components".into(),
                Value::Compound(HashMap::from([(
                    "minecraft:custom_data".into(),
                    Value::Compound(HashMap::from([("other:marker".into(), Value::Int(42))])),
                )])),
            ),
        ]));
        let loaded = with_loaded(original.clone(), true)
            .and_then(|stack| fastnbt::from_bytes::<Value>(&stack).ok());
        assert_eq!(
            loaded.as_ref().and_then(rifle_state),
            Some(ReloadState::Loaded)
        );
        let unloaded = loaded
            .and_then(|stack| with_loaded(stack, false))
            .and_then(|stack| fastnbt::from_bytes::<Value>(&stack).ok());
        assert_eq!(unloaded, Some(original));
    }

    #[test]
    fn reload_rejects_a_changed_stack_or_active_hand() {
        let saved = Value::Compound(HashMap::from([
            ("id".into(), Value::String("musketmod:pistol".into())),
            ("count".into(), Value::Int(1)),
        ]));
        let reload = Reloading {
            start: 0,
            hand: true,
            item: "musketmod:pistol".into(),
            stack: saved.clone(),
        };
        let mut gun = HeldGun {
            hand: true,
            slot: Slot::MainHand,
            saved,
            profile: ballistics::profile("pistol").unwrap(),
            item: "musketmod:pistol".into(),
            loaded: false,
        };
        assert!(reload.matches(Some(true), &gun));
        assert!(!reload.matches(Some(false), &gun));
        assert!(!reload.matches(None, &gun));
        gun.saved = Value::Compound(HashMap::new());
        assert!(!reload.matches(Some(true), &gun));
    }
}
