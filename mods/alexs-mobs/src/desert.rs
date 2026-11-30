//! Desert species from Alex's Mobs 1.22.9.
use super::random;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, World, WorldExtension},
    effects,
    entities::{self, EntitiesExtension, Entity},
    items::{self, Item},
    mob_ai::{self, Goal, goal_control, goal_phase},
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    stacks, tags,
};

pub const ROADRUNNER: &str = "alexsmobs:roadrunner";
pub const RATTLESNAKE: &str = "alexsmobs:rattlesnake";
pub const COMBAT: u64 = 3;
pub const FEATHERS: u64 = 4;
const FEATHER: &str = "alexsmobs:roadrunner_feather";
const BIOMES: &[&str] = &[
    "#minecraft:is_badlands",
    "minecraft:desert",
    "terralith:ancient_sands",
    "terralith:desert_canyon",
    "terralith:desert_oasis",
    "terralith:desert_spires",
    "terralith:red_oasis",
    "terralith:sandstone_valley",
    "terralith:warped_mesa",
    "terralith:white_mesa",
];

pub fn require() -> Result<(), InterfaceUnavailable> {
    let content = content::require()?;
    for extension in [
        WorldExtension::RawBrightness,
        WorldExtension::DescribeState,
        WorldExtension::Raycast,
    ] {
        content.require_extension(extension)?;
    }
    entities::require()?.require_extension(EntitiesExtension::Attackable)?;
    entities::require()?.require_extension(EntitiesExtension::Senses)?;
    effects::require()?.require_effect_veto()?;
    stacks::require()?;
    tags::require()?;
    mobs::require_storage()?;
    Ok(())
}

pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    let floor = Pos {
        y: check.position.y - 1,
        ..check.position
    };
    let mut states = [0];
    let (Ok(content), Ok(tags)) = (content::require(), tags::require()) else {
        return false;
    };
    if !world.read(&[floor], &mut states) {
        return false;
    }
    let Some(state) = content.describe_state(states[0]) else {
        return false;
    };
    let block = state.split('[').next().unwrap_or(&state);
    let valid_floor = block == "minecraft:mud"
        || ["minecraft:sand", "minecraft:red_sand", "minecraft:gravel"].contains(&block)
        || [
            "minecraft:base_stone_overworld",
            "minecraft:dirt",
            "minecraft:terracotta",
            "forge:sand",
            "forge:gravel",
        ]
        .iter()
        .any(|tag| tags.contains("block", tag, block));
    valid_floor
        && world
            .raw_brightness(check.position, 0)
            .is_some_and(|light| light > 8)
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let mobs = mobs::require().map_err(missing)?;
    let ai = mob_ai::require().map_err(missing)?;
    let items = items::require().map_err(missing)?;
    for (id, name, carrier) in [
        (FEATHER, "Roadrunner Feather", "minecraft:feather"),
        (
            "alexsmobs:rattlesnake_rattle",
            "Rattlesnake Rattle",
            "minecraft:rabbit_foot",
        ),
    ] {
        items.add_item(
            reg,
            &Item {
                id,
                display_name: name,
                carrier,
                model: if id == FEATHER {
                    "minecraft:item/feather"
                } else {
                    "minecraft:item/rabbit_foot"
                },
            },
        )?;
    }
    // shortcut: the carriers provide basic movement/idle goals; geometry, baby
    // behavior, native food/temptation and the chicken's egg logic need dedicated host support.
    for (kind, carrier, speed, attack, weight, min_count, max_count) in [
        (
            ROADRUNNER,
            "minecraft:chicken",
            0.45_f32 as f64,
            1.,
            9,
            2,
            2,
        ),
        (
            RATTLESNAKE,
            "minecraft:rabbit",
            0.28_f32 as f64,
            2.,
            12,
            1,
            2,
        ),
    ] {
        let mut attributes = vec![
            ("minecraft:max_health", 8.),
            ("minecraft:attack_damage", attack),
            ("minecraft:movement_speed", speed),
        ];
        if kind == ROADRUNNER {
            attributes.push(("minecraft:follow_range", 10.));
        }
        mobs.add_mob(
            reg,
            &Mob {
                id: kind,
                carrier,
                attributes: &attributes,
            },
        )?;
        // The Forge dry/hot/sandy intersection is desert in vanilla. Other
        // explicitly named release biomes are included without broadening to savanna.
        for biome in BIOMES {
            mobs.add_spawn(
                reg,
                &Spawn {
                    kind,
                    biomes: biome,
                    category: SpawnCategory::Creature,
                    weight,
                    min_count,
                    max_count,
                    location: SpawnLocation::OnGround,
                    carrier_rules: false,
                },
                super::spawn_rule,
            )?;
        }
        ai.add_goal(
            reg,
            &Goal {
                kind,
                key: COMBAT,
                priority: 1,
                controls: goal_control::MOVE | goal_control::LOOK,
            },
        )?;
    }
    ai.add_goal(
        reg,
        &Goal {
            kind: ROADRUNNER,
            key: FEATHERS,
            priority: 0,
            controls: 0,
        },
    )?;
    ai.on_hurt(reg, ROADRUNNER, |_, _, damage, _| {
        !roadrunner_immune(damage)
    })?;
    effects::require()
        .map_err(missing)?
        .on_effect(reg, RATTLESNAKE, |_, _, effect, _, _| {
            effect != "minecraft:poison"
        })?;
    Ok(())
}

fn roadrunner_immune(damage: &str) -> bool {
    matches!(
        damage,
        "minecraft:cactus" | "minecraft:falling_anvil" | "minecraft:fall"
    )
}

fn distance_sq(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum()
}

fn target_kind(
    kind: &str,
    other: Option<&str>,
    carrier: &str,
    player: bool,
    distance: f64,
) -> bool {
    if kind == ROADRUNNER {
        return other == Some(RATTLESNAKE);
    }
    (other.is_none() && carrier == "minecraft:rabbit")
        || other == Some("alexsmobs:jerboa")
        || (player && distance < 4.)
}

fn choose_target(world: World<'_>, mob: Entity<'_>, kind: &str) -> Option<i32> {
    let (Ok(mobs), Ok(entities), Some(view)) = (mobs::require(), entities::require(), mob.view())
    else {
        return None;
    };
    let [x, y, z] = view.position;
    let range = if kind == ROADRUNNER { 10. } else { 16. };
    let retaliator = if kind == RATTLESNAKE {
        mob_ai::require()
            .ok()
            .and_then(|ai| ai.last_hurt_by(mob))
            .filter(|(_, hit)| mob.age().is_some_and(|age| age.saturating_sub(*hit) < 100))
            .map(|(id, _)| id)
    } else {
        None
    };
    let mut best = None;
    let mut best_dist = range * range;
    let mut best_priority = u8::MAX;
    for id in entities.entities_matching(
        world,
        [x - range, y - range, z - range],
        [x + range, y + range, z + range],
        mob.id(),
        0,
    ) {
        let candidate = entities
            .with_entity(world, id, |target| {
                let other = target.view()?;
                let dist = distance_sq(view.position, other.position);
                let player = matches!(mobs.game_mode(target), Some(0 | 2));
                let other_kind = mobs.kind(target);
                if target.is_attackable() != Some(true) {
                    return None;
                }
                let priority = if target_kind(kind, other_kind, target.type_id(), player, dist) {
                    match (kind, other_kind) {
                        (ROADRUNNER, _) | (RATTLESNAKE, None) if !player => 1,
                        (RATTLESNAKE, Some("alexsmobs:jerboa")) => 2,
                        _ => 4,
                    }
                } else if retaliator == Some(id) {
                    3
                } else {
                    return None;
                };
                let mut from = view.position;
                from[1] += mob.eye_height()?;
                let mut to = other.position;
                to[1] += target.eye_height()?;
                let (block, hit) = world.raycast(from, to, Some(mob.id()))?;
                (block.is_none() || hit == Some(id)).then_some((priority, dist))
            })
            .flatten();
        if let Some((priority, dist)) = candidate
            && dist < range * range
            && (priority < best_priority || (priority == best_priority && dist < best_dist))
        {
            best_dist = dist;
            best_priority = priority;
            best = Some(id);
        }
    }
    best
}

// Saved countdown and attack timing. The attack is transient and cleared on goal stop/start.
#[derive(Clone, Copy, Default)]
struct State {
    feathers: u32,
    attack_at: i64,
    next_attack: i64,
}
impl State {
    fn decode(bytes: &[u8]) -> Self {
        if bytes.len() != 20 {
            return Self::default();
        }
        Self {
            feathers: u32::from_le_bytes(bytes[..4].try_into().unwrap()),
            attack_at: i64::from_le_bytes(bytes[4..12].try_into().unwrap()),
            next_attack: i64::from_le_bytes(bytes[12..].try_into().unwrap()),
        }
    }
    fn encode(self) -> [u8; 20] {
        let mut bytes = [0; 20];
        bytes[..4].copy_from_slice(&self.feathers.to_le_bytes());
        bytes[4..12].copy_from_slice(&self.attack_at.to_le_bytes());
        bytes[12..].copy_from_slice(&self.next_attack.to_le_bytes());
        bytes
    }
}

fn read_state(mobs: mobs::Mobs, mob: Entity<'_>) -> State {
    mobs.state(mob)
        .map_or_else(State::default, |data| State::decode(&data))
}

fn feather_interval() -> u32 {
    24000 + random(24000) as u32
}

fn baby(mob: Entity<'_>) -> bool {
    // Only read full carrier NBT when a drop or bite needs age. No host ABI change.
    mobs::require_storage()
        .ok()
        .and_then(|storage| storage.save(mob))
        .and_then(|bytes| {
            fastnbt::from_bytes::<std::collections::HashMap<String, fastnbt::Value>>(&bytes).ok()
        })
        .and_then(|nbt| match nbt.get("Age") {
            Some(fastnbt::Value::Int(age)) => Some(*age < 0),
            _ => None,
        })
        .unwrap_or(false)
}

fn feather_tick(world: World<'_>, mob: Entity<'_>, mobs: mobs::Mobs) {
    let mut state = read_state(mobs, mob);
    if state.feathers == 0 {
        state.feathers = feather_interval();
    }
    state.feathers -= 1;
    if state.feathers == 0 {
        if baby(mob) {
            state.feathers = 20;
        } else {
            let stack = std::collections::HashMap::from([
                ("id", fastnbt::Value::String(FEATHER.to_owned())),
                ("count", fastnbt::Value::Int(1)),
            ]);
            if let (Ok(api), Ok(bytes), Some(view)) =
                (stacks::require(), fastnbt::to_bytes(&stack), mob.view())
            {
                api.spawn(world, view.position, [0.; 3], &bytes);
            }
            state.feathers = feather_interval();
        }
    }
    mobs.set_state(mob, &state.encode());
}

fn bite(kind: &str, target_kind: Option<&str>, baby: bool) -> (f32, Option<u8>) {
    if kind == ROADRUNNER {
        (2., None)
    } else if target_kind == Some(ROADRUNNER) {
        (1., None)
    } else if baby {
        (4., Some(4))
    } else {
        (2., Some(2))
    }
}

pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(mobs), Ok(ai), Ok(entities)) =
        (mobs::require(), mob_ai::require(), entities::require())
    else {
        return false;
    };
    let Some(kind) = mobs.kind(mob) else {
        return false;
    };
    if key == FEATHERS {
        if phase == goal_phase::TICK {
            feather_tick(world, mob, mobs);
        }
        return matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE);
    }
    let mut state = read_state(mobs, mob);
    if phase == goal_phase::CAN_START {
        // Source target selection uses a random interval, not a scan every tick.
        let interval = if kind == ROADRUNNER { 55 } else { 3 };
        return random(interval) == 0 && choose_target(world, mob, kind).is_some();
    }
    if phase == goal_phase::START {
        ai.set_target(world, mob, choose_target(world, mob, kind));
        state.attack_at = 0;
        state.next_attack = 0;
        mobs.set_state(mob, &state.encode());
        return false;
    }
    if phase == goal_phase::STOP {
        ai.stop(mob);
        ai.set_target(world, mob, None);
        state.attack_at = 0;
        mobs.set_state(mob, &state.encode());
        return false;
    }
    let (Some(id), Some(view), Some(now)) = (ai.target(mob), mob.view(), world.game_time()) else {
        return false;
    };
    let target = entities
        .with_entity(world, id, |target| {
            (target.is_attackable() == Some(true))
                .then(|| target.view())
                .flatten()
                .map(|v| (v.position, mobs.kind(target)))
        })
        .flatten();
    let Some((position, target_kind)) = target else {
        return false;
    };
    let dist = distance_sq(view.position, position);
    if phase == goal_phase::CONTINUE {
        return dist < if kind == ROADRUNNER { 100. } else { 256. };
    }
    if phase != goal_phase::TICK {
        return false;
    }
    let (reach, delay, cooldown, speed) = if kind == ROADRUNNER {
        (1.3_f64, 3, 20, 1.)
    } else {
        (2., 8, 20, 1.2)
    };
    ai.look_at(mob, position);
    if dist >= reach * reach {
        if !ai.navigating(mob) || now % 10 == 0 {
            ai.walk_to(mob, position, speed);
        }
    } else {
        ai.stop(mob);
        if state.attack_at == 0 && now >= state.next_attack {
            state.attack_at = now + delay;
            state.next_attack = now + cooldown;
            mobs.set_state(mob, &state.encode());
        }
    }
    if state.attack_at != 0 && now >= state.attack_at {
        state.attack_at = 0;
        mobs.set_state(mob, &state.encode());
        if dist < reach * reach {
            let (damage, poison) = bite(kind, target_kind, kind == RATTLESNAKE && baby(mob));
            ai.attack(world, mob, id, damage);
            if let Some(amplifier) = poison {
                entities.with_entity(world, id, |target| {
                    target.add_effect("minecraft:poison", 300, amplifier, false, true)
                });
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn desert_combat_matches_release_exceptions() {
        assert_eq!(bite(ROADRUNNER, Some(RATTLESNAKE), false), (2., None));
        assert_eq!(bite(RATTLESNAKE, Some(ROADRUNNER), true), (1., None));
        assert_eq!(bite(RATTLESNAKE, None, false), (2., Some(2)));
        assert_eq!(bite(RATTLESNAKE, None, true), (4., Some(4)));
        assert!(target_kind(
            ROADRUNNER,
            Some(RATTLESNAKE),
            "minecraft:rabbit",
            false,
            10.
        ));
        assert!(!target_kind(
            ROADRUNNER,
            None,
            "minecraft:rabbit",
            false,
            1.
        ));
        assert!(!target_kind(
            RATTLESNAKE,
            Some(RATTLESNAKE),
            "minecraft:rabbit",
            false,
            1.
        ));
        assert!(!target_kind(
            RATTLESNAKE,
            None,
            "minecraft:player",
            true,
            4.
        ));
        assert!(target_kind(
            RATTLESNAKE,
            None,
            "minecraft:player",
            true,
            3.99
        ));
    }
    #[test]
    fn state_and_feather_range() {
        let state = State {
            feathers: 47999,
            attack_at: 123,
            next_attack: 140,
        };
        assert_eq!(State::decode(&state.encode()).encode(), state.encode());
        assert_eq!(State::decode(&[1, 2]).encode(), [0; 20]);
        for _ in 0..1000 {
            assert!((24000..48000).contains(&feather_interval()));
        }
        assert!(roadrunner_immune("minecraft:cactus"));
        assert!(roadrunner_immune("minecraft:falling_anvil"));
        assert!(roadrunner_immune("minecraft:fall"));
        assert!(!roadrunner_immune("minecraft:mob_attack"));
    }
}
