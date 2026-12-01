//! Anaconda, Komodo dragon, warped toad, tarantula hawk and bone serpent
//! from the official 1.22.9 release.
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{self, World},
    effects,
    entities::{self, Entity, EntityChange, SET_MOTION},
    items::{self, Item},
    mob_ai::{self, Goal, goal_control, goal_phase},
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    tags,
};

pub const ANACONDA: &str = "alexsmobs:anaconda";
pub const KOMODO: &str = "alexsmobs:komodo_dragon";
pub const TOAD: &str = "alexsmobs:warped_toad";
pub const HAWK: &str = "alexsmobs:tarantula_hawk";
pub const SERPENT: &str = "alexsmobs:bone_serpent";
pub const ANACONDA_MELEE: u64 = 5001;
pub const ANACONDA_PREY: u64 = 5002;
pub const ANACONDA_RETALIATION: u64 = 5003;
pub const KOMODO_SPIT: u64 = 5004;
pub const TOAD_TONGUE: u64 = 5005;
pub const TOAD_PREY: u64 = 5006;
pub const TOAD_RETALIATION: u64 = 5007;

fn spit_interval() -> u32 {
    24000 + super::random(12000) as u32
}

// Count only ticks spent loaded and adult, like EntityKomodoDragon.tick.
// Until the per-entity tick ABI lands, this runs as an always-active goal;
// world time accounts for the alternating selector cadence.
fn spit_tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(mobs), Some(now), Some(view)) = (mobs::require(), world.game_time(), mob.view()) else {
        return;
    };
    let saved = mobs.state(mob).unwrap_or_default();
    let (mut remaining, last, mut baby, sample_at) = if saved.len() == 24 {
        (
            u32::from_le_bytes(saved[..4].try_into().unwrap()),
            i64::from_le_bytes(saved[4..12].try_into().unwrap()),
            u32::from_le_bytes(saved[12..16].try_into().unwrap()),
            i64::from_le_bytes(saved[16..24].try_into().unwrap()),
        )
    } else {
        (spit_interval(), now - 1, 0, 0)
    };
    let elapsed = now.saturating_sub(last).clamp(0, 2) as u32;
    if elapsed == 0 {
        return;
    }
    let was_baby = baby > 0;
    let sample_at = if now >= sample_at || now < sample_at - 20 {
        let Some(nbt) = super::mob_nbt(mob) else {
            return;
        };
        baby = match nbt.get("Age") {
            Some(fastnbt::Value::Int(age)) if *age < 0 => age.unsigned_abs(),
            _ => 0,
        };
        now + 20
    } else {
        baby = baby.saturating_sub(elapsed);
        sample_at
    };
    if !was_baby && baby == 0 {
        remaining = remaining.saturating_sub(elapsed);
        if remaining == 0 {
            let stack = super::MobNbt::from([
                (
                    "id".into(),
                    fastnbt::Value::String("alexsmobs:komodo_spit".into()),
                ),
                ("count".into(), fastnbt::Value::Int(1)),
            ]);
            if let (Ok(api), Ok(bytes)) =
                (moddedmc_api::stacks::require(), fastnbt::to_bytes(&stack))
                && api.spawn(world, view.position, [0.; 3], &bytes).is_some()
            {
                remaining = spit_interval();
            }
        }
    }
    let mut bytes = [0; 24];
    bytes[..4].copy_from_slice(&remaining.to_le_bytes());
    bytes[4..12].copy_from_slice(&now.to_le_bytes());
    bytes[12..16].copy_from_slice(&baby.to_le_bytes());
    bytes[16..].copy_from_slice(&sample_at.to_le_bytes());
    mobs.set_state(mob, &bytes);
}

// Target identity is persisted with the timer so a reused runtime ID cannot
// inherit a constriction or an unfinished targeting decision.
#[derive(Clone, Copy, Default)]
struct AttackState {
    victim: Option<[u8; 16]>,
    started: i64,
    next_bite: i64,
    last_damage_tick: i64,
}

impl AttackState {
    fn decode(bytes: &[u8]) -> Self {
        if bytes.len() != 41 || bytes[0] > 1 {
            return Self::default();
        }
        Self {
            victim: (bytes[0] == 1).then(|| bytes[1..17].try_into().unwrap()),
            started: i64::from_le_bytes(bytes[17..25].try_into().unwrap()),
            next_bite: i64::from_le_bytes(bytes[25..33].try_into().unwrap()),
            last_damage_tick: i64::from_le_bytes(bytes[33..41].try_into().unwrap()),
        }
    }

    fn encode(self) -> [u8; 41] {
        let mut bytes = [0; 41];
        if let Some(victim) = self.victim {
            bytes[0] = 1;
            bytes[1..17].copy_from_slice(&victim);
        }
        bytes[17..25].copy_from_slice(&self.started.to_le_bytes());
        bytes[25..33].copy_from_slice(&self.next_bite.to_le_bytes());
        bytes[33..41].copy_from_slice(&self.last_damage_tick.to_le_bytes());
        bytes
    }

    fn clear(&mut self) {
        self.victim = None;
        self.started = 0;
        self.last_damage_tick = 0;
    }
}

fn constriction_damage(max_health: f32) -> f32 {
    (0.25 * max_health.clamp(4., 50.)).max(4.)
}

fn constriction_due(state: &AttackState, now: i64) -> bool {
    let elapsed = now.saturating_sub(state.started);
    elapsed >= 40 && elapsed % 20 == 0 && state.last_damage_tick != now
}

fn motion(entity: Entity<'_>, motion: [f64; 3]) {
    entity.change(&EntityChange {
        mask: SET_MOTION,
        motion,
        ..Default::default()
    });
}

fn valid_target(mobs: mobs::Mobs, mob: Entity<'_>, target: Entity<'_>) -> bool {
    target.is_attackable() == Some(true)
        && !matches!(mobs.game_mode(target), Some(1 | 3))
        && !mobs.allied(mob, target)
}

fn read_bytes(mob: Entity<'_>, key: &str) -> Option<Vec<u8>> {
    let data: super::MobNbt = fastnbt::from_bytes(&mob.data(key)?).ok()?;
    match data.get("Bytes")? {
        fastnbt::Value::ByteArray(bytes) => Some(bytes.iter().map(|b| *b as u8).collect()),
        _ => None,
    }
}

fn write_bytes(mob: Entity<'_>, key: &str, bytes: &[u8]) -> bool {
    let data = super::MobNbt::from([(
        "Bytes".into(),
        fastnbt::Value::ByteArray(fastnbt::ByteArray::new(
            bytes.iter().map(|b| *b as i8).collect(),
        )),
    )]);
    fastnbt::to_bytes(&data).is_ok_and(|nbt| mob.set_data(key, &nbt))
}

fn anaconda_combat(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(mobs), Ok(ai), Ok(entities)) =
        (mobs::require(), mob_ai::require(), entities::require())
    else {
        return false;
    };
    let mut state = mobs
        .state(mob)
        .map_or_else(AttackState::default, |b| AttackState::decode(&b));
    if phase == goal_phase::STOP {
        ai.stop(mob);
        mobs.set_no_gravity(mob, false);
        state.clear();
        mobs.set_state(mob, &state.encode());
        return false;
    }
    let (Some(id), Some(view), Some(now)) = (ai.target(mob), mob.view(), world.game_time()) else {
        if state.victim.is_some() {
            state.clear();
            mobs.set_no_gravity(mob, false);
            mobs.set_state(mob, &state.encode());
        }
        return false;
    };
    let result = entities.with_entity(world, id, |target| {
        if !valid_target(mobs, mob, target) {
            return false;
        }
        let (Some(target_view), Some(body), Some(uuid)) =
            (target.view(), target.body(), mobs.uuid(target))
        else {
            return false;
        };
        if matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE) {
            return true;
        }
        if phase != goal_phase::TICK {
            return false;
        }
        let width = body.max[0] - body.min[0];
        let delta = std::array::from_fn::<_, 3, _>(|i| target_view.position[i] - view.position[i]);
        let distance = delta.iter().map(|d| d * d).sum::<f64>().sqrt();
        if state.victim != Some(uuid) && state.victim.is_some() {
            state.clear();
            mobs.set_no_gravity(mob, false);
        }
        if state.victim.is_none() && now >= state.next_bite && distance < 1. + width {
            ai.attack(world, mob, id, 4.);
            state.next_bite = now + 5 + super::random(5) as i64;
            if width <= 2.
                && mobs.kind(target) != Some(ANACONDA)
                && target.flags() & entities::ENTITY_ALIVE != 0
            {
                state.victim = Some(uuid);
                state.started = now;
            }
        }
        if state.victim.is_some() {
            ai.stop(mob);
            let angle = f64::from(target_view.body_yaw - 45.).to_radians();
            let radius = -0.5 * width;
            motion(
                mob,
                [
                    delta[0] + radius * (std::f64::consts::PI + angle).sin(),
                    body.max[1] - view.position[1],
                    delta[2] + radius * angle.cos(),
                ],
            );
            motion(
                target,
                [0., if target_view.on_ground { 0. } else { -0.08 }, 0.],
            );
            mob.reset_fall_distance();
            mobs.set_no_gravity(mob, true);
            if constriction_due(&state, now)
                && let Some((_, max)) = mobs.health(target)
            {
                ai.attack(world, mob, id, constriction_damage(max));
                state.last_damage_tick = now;
            }
            if target.flags() & entities::ENTITY_ALIVE == 0 {
                state.clear();
                mobs.set_no_gravity(mob, false);
            }
        } else {
            ai.walk_to(mob, target_view.position, 1.3);
        }
        mobs.set_state(mob, &state.encode());
        false
    });
    result.unwrap_or(false)
}

// The prey goal uses the release tag (including cross-mod species), without a
// visibility requirement. Player targeting waits for native difficulty/love
// and the food interaction's passive timer.
fn prey_target(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(mobs), Ok(ai), Ok(entities), Some(view)) = (
        mobs::require(),
        mob_ai::require(),
        entities::require(),
        mob.view(),
    ) else {
        return false;
    };
    let pending_key = match key {
        ANACONDA_PREY => "alexsmobs:anaconda_prey",
        ANACONDA_RETALIATION => "alexsmobs:anaconda_retaliation",
        TOAD_PREY => "alexsmobs:toad_prey",
        TOAD_RETALIATION => "alexsmobs:toad_retaliation",
        _ => return false,
    };
    let (prey_tag, chance, last_hit_key) = if matches!(key, TOAD_PREY | TOAD_RETALIATION) {
        (
            "alexsmobs:warped_toad_targets",
            50,
            "alexsmobs:toad_last_hit",
        )
    } else {
        (
            "alexsmobs:anaconda_targets",
            100,
            "alexsmobs:anaconda_last_hit",
        )
    };
    let range = mob.attribute_value("minecraft:follow_range").unwrap_or(32.);
    if phase == goal_phase::CAN_START {
        let candidate = if matches!(key, ANACONDA_PREY | TOAD_PREY) {
            if super::random(chance) != 0 {
                return false;
            }
            let Ok(tags) = tags::require() else {
                return false;
            };
            let mut nearest = None;
            let mut distance = range * range;
            for id in entities.entities_matching(
                world,
                view.position.map(|v| v - range),
                view.position.map(|v| v + range),
                mob.id(),
                0,
            ) {
                entities.with_entity(world, id, |target| {
                    let kind = mobs.kind(target).unwrap_or_else(|| target.type_id());
                    if !valid_target(mobs, mob, target)
                        || !tags.contains("entity_type", prey_tag, kind)
                    {
                        return;
                    }
                    if let Some(other) = target.view() {
                        let d = view
                            .position
                            .into_iter()
                            .zip(other.position)
                            .map(|(a, b)| (a - b) * (a - b))
                            .sum::<f64>();
                        if d < distance {
                            distance = d;
                            nearest = Some(id);
                        }
                    }
                });
            }
            nearest.map(|id| (id, -1))
        } else {
            ai.last_hurt_by(mob).filter(|(_, tick)| {
                let last = read_bytes(mob, last_hit_key)
                    .and_then(|b| <[u8; 4]>::try_from(b).ok())
                    .map(i32::from_le_bytes);
                last != Some(*tick)
                    && mob
                        .age()
                        .is_some_and(|age| age.saturating_sub(*tick) <= 100)
            })
        };
        let Some((id, hit)) = candidate else {
            return false;
        };
        let Some(uuid) = entities
            .with_entity(world, id, |target| {
                valid_target(mobs, mob, target)
                    .then(|| mobs.uuid(target))
                    .flatten()
            })
            .flatten()
        else {
            return false;
        };
        let mut bytes = [0; 24];
        bytes[..4].copy_from_slice(&id.to_le_bytes());
        bytes[4..20].copy_from_slice(&uuid);
        bytes[20..].copy_from_slice(&hit.to_le_bytes());
        return write_bytes(mob, pending_key, &bytes);
    }
    let Some(bytes) = read_bytes(mob, pending_key).filter(|b| b.len() == 24) else {
        return false;
    };
    let id = i32::from_le_bytes(bytes[..4].try_into().unwrap());
    let uuid: [u8; 16] = bytes[4..20].try_into().unwrap();
    let hit = i32::from_le_bytes(bytes[20..].try_into().unwrap());
    if phase == goal_phase::STOP {
        if ai.target(mob) == Some(id) {
            ai.set_target(world, mob, None);
        }
        mob.set_data(pending_key, &[]);
        return false;
    }
    let valid = entities
        .with_entity(world, id, |target| {
            valid_target(mobs, mob, target)
                && mobs.uuid(target) == Some(uuid)
                && target.view().is_some_and(|other| {
                    view.position
                        .into_iter()
                        .zip(other.position)
                        .map(|(a, b)| (a - b) * (a - b))
                        .sum::<f64>()
                        <= range * range
                })
        })
        .unwrap_or(false);
    if phase == goal_phase::START && valid && ai.set_target(world, mob, Some(id)) && hit >= 0 {
        write_bytes(mob, last_hit_key, &hit.to_le_bytes());
    }
    phase == goal_phase::CONTINUE && valid && ai.target(mob) == Some(id)
}

const TONGUE_STATE: &str = "alexsmobs:toad_tongue";

// Extension takes five ticks; retraction pulls the victim and hits once
// when the animation reaches half a unit. The UUID binds the entire attack.
fn toad_tongue(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(mobs), Ok(ai), Ok(entities), Some(now), Some(view)) = (
        mobs::require(),
        mob_ai::require(),
        entities::require(),
        world.game_time(),
        mob.view(),
    ) else {
        return false;
    };
    let saved = read_bytes(mob, TONGUE_STATE).unwrap_or_default();
    let mut state = saved
        .get(..41)
        .map_or_else(AttackState::default, AttackState::decode);
    let mut tongue_length = saved
        .get(41..49)
        .and_then(|bytes| bytes.try_into().ok())
        .map_or(1., f64::from_le_bytes);
    if phase == goal_phase::STOP {
        ai.stop(mob);
        state.clear();
        state.next_bite = now + 20;
        write_bytes(mob, TONGUE_STATE, &state.encode());
        return false;
    }
    if !mobs.passengers(mob).is_empty() {
        return false;
    }
    let Some(id) = ai.target(mob) else {
        return false;
    };
    entities
        .with_entity(world, id, |target| {
            if !valid_target(mobs, mob, target) {
                return false;
            }
            let (Some(other), Some(uuid), Some(eye), Some(other_eye), Some(body)) = (
                target.view(),
                mobs.uuid(target),
                mob.eye_height(),
                target.eye_height(),
                target.body(),
            ) else {
                return false;
            };
            if matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE) {
                return true;
            }
            if phase != goal_phase::TICK {
                return false;
            }
            let delta = std::array::from_fn::<_, 3, _>(|i| other.position[i] - view.position[i]);
            let distance = delta.iter().map(|d| d * d).sum::<f64>().sqrt();
            let from = [view.position[0], view.position[1] + eye, view.position[2]];
            let to = [
                other.position[0],
                other.position[1] + other_eye,
                other.position[2],
            ];
            if state.victim.is_some_and(|victim| victim != uuid) {
                state.clear();
            }
            if state.victim.is_none()
                && now >= state.next_bite
                && distance < 8.
                && world
                    .raycast(from, to, Some(mob.id()))
                    .is_some_and(|(block, hit)| block.is_none() || hit == Some(id))
            {
                state.victim = Some(uuid);
                tongue_length = (distance + 2.).max(1.);
                state.started = now;
                state.next_bite = now + 10;
            }
            if state.victim == Some(uuid) {
                let elapsed = now.saturating_sub(state.started);
                if elapsed < 5 {
                    ai.look_at(mob, to);
                } else if elapsed <= 12 || state.last_damage_tick == 0 {
                    let progress = (4. - 0.5 * (elapsed - 5) as f64).max(0.5);
                    let radius = progress * 0.2 * 1.2 * tongue_length * 0.6;
                    let yaw = f64::from(view.body_yaw).to_radians();
                    motion(
                        target,
                        [
                            -delta[0] - radius * yaw.sin(),
                            -delta[1] + eye - (body.max[1] - body.min[1]),
                            -delta[2] + radius * yaw.cos(),
                        ],
                    );
                    if elapsed >= 12 && state.last_damage_tick == 0 {
                        let damage = if mobs.kind(target) == Some("alexsmobs:crimson_mosquito") {
                            f32::MAX
                        } else {
                            mob.attribute_value("minecraft:attack_damage").unwrap_or(2.) as f32
                        };
                        ai.attack(world, mob, id, damage);
                        state.last_damage_tick = now.max(1);
                    }
                } else {
                    state.clear();
                }
            }
            ai.walk_to(mob, other.position, 1.4);
            let mut bytes = state.encode().to_vec();
            bytes.extend_from_slice(&tongue_length.to_le_bytes());
            write_bytes(mob, TONGUE_STATE, &bytes);
            false
        })
        .unwrap_or(false)
}

pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    match key {
        KOMODO_SPIT => {
            if phase == goal_phase::TICK {
                spit_tick(world, mob);
            }
            matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        }
        ANACONDA_MELEE => anaconda_combat(phase, world, mob),
        ANACONDA_PREY | ANACONDA_RETALIATION | TOAD_PREY | TOAD_RETALIATION => {
            prey_target(phase, key, world, mob)
        }
        TOAD_TONGUE => toad_tongue(phase, world, mob),
        _ => false,
    }
}

const SWAMPS: &[&str] = &[
    "minecraft:swamp",
    "minecraft:mangrove_swamp",
    "terralith:ice_marsh",
    "terralith:orchid_swamp",
    "terralith:amethyst_rainforest",
    "terralith:tropical_jungle",
    "terralith:skylands_summer",
];
const KOMODO_BIOMES: &[&str] = &[
    "minecraft:sparse_jungle",
    "terralith:sandstone_valley",
    "terralith:red_oasis",
    "terralith:skylands_summer",
    "biomesoplenty:tropics",
];
const TOAD_BIOMES: &[&str] = &[
    "minecraft:warped_forest",
    "byg:crimson_gardens",
    "byg:warped_desert",
    "incendium:inverted_forest",
    "incendium:quartz_flats",
];
const HAWK_BIOMES: &[&str] = &[
    "minecraft:desert",
    "terralith:ancient_sands",
    "terralith:desert_canyon",
    "terralith:desert_oasis",
    "terralith:desert_spires",
    "terralith:sandstone_valley",
    "terralith:red_oasis",
];

struct Species {
    kind: &'static str,
    carrier: &'static str,
    attributes: &'static [(&'static str, f64)],
    biomes: &'static [&'static str],
    weight: i32,
    group: (i32, i32),
}

// shortcut: native carriers are provisional until species-sized movement,
// swimming, flying and client rendering are available. The Java attributes
// and spawn pool entries are independent of those carrier visuals.
const SPECIES: &[Species] = &[
    Species {
        kind: ANACONDA,
        carrier: "minecraft:ocelot",
        attributes: &[
            ("minecraft:max_health", 40.),
            ("minecraft:movement_speed", 0.15_f32 as f64),
        ],
        biomes: SWAMPS,
        weight: 12,
        group: (1, 1),
    },
    Species {
        kind: KOMODO,
        carrier: "minecraft:wolf",
        attributes: &[
            ("minecraft:max_health", 30.),
            ("minecraft:armor", 0.),
            ("minecraft:attack_damage", 4.),
            ("minecraft:movement_speed", 0.23_f32 as f64),
        ],
        biomes: KOMODO_BIOMES,
        weight: 16,
        group: (1, 2),
    },
    Species {
        kind: TOAD,
        carrier: "minecraft:frog",
        attributes: &[
            ("minecraft:max_health", 30.),
            ("minecraft:follow_range", 32.),
            ("minecraft:attack_damage", 2.),
            ("minecraft:knockback_resistance", 0.25),
            ("minecraft:movement_speed", 0.2_f32 as f64),
        ],
        biomes: TOAD_BIOMES,
        weight: 30,
        group: (5, 5),
    },
    Species {
        kind: HAWK,
        carrier: "minecraft:bee",
        attributes: &[
            ("minecraft:max_health", 18.),
            ("minecraft:armor", 4.),
            ("minecraft:follow_range", 32.),
            ("minecraft:movement_speed", 0.3_f32 as f64),
            ("minecraft:attack_damage", 5.),
        ],
        biomes: HAWK_BIOMES,
        weight: 6,
        group: (1, 1),
    },
    Species {
        kind: SERPENT,
        carrier: "minecraft:strider",
        attributes: &[
            ("minecraft:max_health", 25.),
            ("minecraft:follow_range", 32.),
            ("minecraft:attack_damage", 5.),
            ("minecraft:movement_speed", 1.45_f32 as f64),
        ],
        biomes: &["#minecraft:is_nether"],
        weight: 8,
        group: (1, 1),
    },
];

pub fn owns(kind: &str) -> bool {
    SPECIES.iter().any(|s| s.kind == kind)
}

fn item_defaults(id: &str, carrier: &str) -> Option<Vec<u8>> {
    use fastnbt::Value;
    fn text(s: &str) -> Value {
        Value::String(s.into())
    }
    fn compound(entries: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
        Value::Compound(entries.into_iter().map(|(k, v)| (k.into(), v)).collect())
    }
    let components = match id {
        "alexsmobs:bone_serpent_tooth" => compound([(
            "minecraft:damage_resistant",
            compound([("types", text("#minecraft:is_fire"))]),
        )]),
        "alexsmobs:tarantula_hawk_elytra" => compound([
            ("minecraft:max_damage", Value::Int(800)),
            ("minecraft:rarity", text("uncommon")),
            (
                "minecraft:enchantable",
                compound([("value", Value::Int(5))]),
            ),
            (
                "minecraft:repairable",
                compound([("items", text("alexsmobs:tarantula_hawk_wing_fragment"))]),
            ),
            (
                "minecraft:attribute_modifiers",
                Value::List(vec![compound([
                    ("type", text("minecraft:armor")),
                    ("id", text("alexsmobs:tarantula_hawk_elytra/armor")),
                    ("amount", Value::Double(3.)),
                    ("operation", text("add_value")),
                    ("slot", text("chest")),
                ])]),
            ),
            (
                "minecraft:equippable",
                compound([
                    ("slot", text("chest")),
                    ("equip_sound", text("minecraft:item.armor.equip_leather")),
                    ("asset_id", text("minecraft:elytra")),
                ]),
            ),
        ]),
        _ => return None,
    };
    fastnbt::to_bytes(&super::MobNbt::from([
        ("id".into(), text(carrier)),
        ("components".into(), components),
    ]))
    .ok()
}

fn block_at(world: World<'_>, pos: Pos) -> Option<String> {
    let mut state = [0];
    if !world.read(&[pos], &mut state) {
        return None;
    }
    content::require()
        .ok()?
        .describe_state(state[0])
        .map(|state| state.split('[').next().unwrap_or(&state).to_owned())
}

fn lava(world: World<'_>, pos: Pos) -> bool {
    world
        .fluid_id(pos)
        .is_some_and(|id| matches!(id.as_str(), "minecraft:lava" | "minecraft:flowing_lava"))
}

fn floor_tag(world: World<'_>, pos: Pos, tag: &str) -> bool {
    block_at(world, pos)
        .is_some_and(|block| tags::require().is_ok_and(|tags| tags.contains("block", tag, &block)))
}

pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    let pos = check.position;
    let floor = Pos {
        y: pos.y - 1,
        ..pos
    };
    let bright = || world.raw_brightness(pos, 0).is_some_and(|light| light > 8);
    match check.kind {
        // shortcut: vanilla overworld sea level is 63; a dimension-specific
        // sea-level query is needed for modded dimension generators.
        ANACONDA => pos.y < 67 && floor_tag(world, floor, "alexsmobs:anaconda_spawns"),
        KOMODO => floor_tag(world, floor, "alexsmobs:komodo_dragon_spawns") && bright(),
        TOAD => lava(world, floor) || world.face_sturdy(floor, 1),
        HAWK => {
            floor_tag(world, floor, "alexsmobs:tarantula_hawk_spawns") && bright()
                || tags::require().is_ok_and(|tags| {
                    tags.contains(
                        "worldgen/biome",
                        "alexsmobs:spawns_nether_tarantula_hawks",
                        check.biome,
                    )
                })
        }
        SERPENT => {
            if super::random(40) != 0
                || tags::require().is_ok_and(|tags| {
                    tags.contains("worldgen/biome", "forge:no_default_monsters", check.biome)
                })
            {
                return false;
            }
            // The release checks for air above the lava column. Limit the
            // search to the loaded world and fail closed on unavailable data.
            for y in pos.y.saturating_add(1)..pos.y.saturating_add(384) {
                let at = Pos { y, ..pos };
                if !lava(world, at) {
                    return block_at(world, at).is_some_and(|id| {
                        matches!(
                            id.as_str(),
                            "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
                        )
                    });
                }
            }
            false
        }
        _ => false,
    }
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let mobs = mobs::require().map_err(missing)?;
    for species in SPECIES {
        mobs.add_mob(
            reg,
            &Mob {
                id: species.kind,
                carrier: species.carrier,
                attributes: species.attributes,
            },
        )?;
        for biome in species.biomes {
            mobs.add_spawn(
                reg,
                &Spawn {
                    kind: species.kind,
                    biomes: biome,
                    category: if species.kind == SERPENT {
                        SpawnCategory::Monster
                    } else {
                        SpawnCategory::Creature
                    },
                    weight: species.weight,
                    min_count: species.group.0,
                    max_count: species.group.1,
                    location: if species.kind == SERPENT {
                        SpawnLocation::InLava
                    } else {
                        SpawnLocation::OnGround
                    },
                    carrier_rules: false,
                },
                super::spawn_rule,
            )?;
        }
    }
    let items = items::require().map_err(missing)?;
    for (id, display_name, carrier, model) in [
        (
            "alexsmobs:bone_serpent_tooth",
            "Bone Serpent Tooth",
            "minecraft:bone",
            "minecraft:item/bone",
        ),
        (
            "alexsmobs:komodo_spit",
            "Komodo Spit",
            "minecraft:slime_ball",
            "minecraft:item/slime_ball",
        ),
        (
            "alexsmobs:komodo_spit_bottle",
            "Komodo Spit Bottle",
            "minecraft:glass_bottle",
            "minecraft:item/glass_bottle",
        ),
        (
            "alexsmobs:poison_bottle",
            "Poison Bottle",
            "minecraft:glass_bottle",
            "minecraft:item/glass_bottle",
        ),
        (
            "alexsmobs:tarantula_hawk_wing_fragment",
            "Tarantula Hawk Wing Fragment",
            "minecraft:feather",
            "minecraft:item/feather",
        ),
        (
            "alexsmobs:tarantula_hawk_wing",
            "Tarantula Hawk Wing",
            "minecraft:paper",
            "minecraft:item/paper",
        ),
        (
            "alexsmobs:tarantula_hawk_elytra",
            "Tarantula Hawk Elytra",
            "minecraft:elytra",
            "minecraft:item/elytra",
        ),
        (
            "alexsmobs:shed_snake_skin",
            "Shed Snake Skin",
            "minecraft:leather",
            "minecraft:item/leather",
        ),
    ] {
        let item = Item {
            id,
            display_name,
            carrier,
            model,
        };
        if let Some(defaults) = item_defaults(id, carrier) {
            items::require_defaults()
                .map_err(missing)?
                .add_item(reg, &item, &defaults)?;
        } else {
            items.add_item(reg, &item)?;
        }
    }
    let effects = effects::require().map_err(missing)?;
    effects.on_effect(reg, KOMODO, super::effect_veto)?;
    effects.on_effect(reg, SERPENT, super::effect_veto)?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.add_goal(
        reg,
        &Goal {
            kind: KOMODO,
            key: KOMODO_SPIT,
            priority: 0,
            controls: 0,
        },
    )?;
    for (key, priority, controls) in [
        (ANACONDA_MELEE, 2, goal_control::MOVE | goal_control::LOOK),
        (ANACONDA_PREY, 1, goal_control::TARGET),
        (ANACONDA_RETALIATION, 3, goal_control::TARGET),
    ] {
        ai.add_goal(
            reg,
            &Goal {
                kind: ANACONDA,
                key,
                priority,
                controls,
            },
        )?;
    }
    for kind in [TOAD, SERPENT] {
        ai.on_hurt(reg, kind, super::hurt_veto)?;
    }
    for (key, priority, controls) in [
        (TOAD_TONGUE, 1, goal_control::MOVE | goal_control::LOOK),
        (TOAD_PREY, 4, goal_control::TARGET),
        (TOAD_RETALIATION, 5, goal_control::TARGET),
    ] {
        ai.add_goal(
            reg,
            &Goal {
                kind: TOAD,
                key,
                priority,
                controls,
            },
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_equipment_defaults_keep_fire_resistance_and_chest_armor() {
        use fastnbt::Value;
        let tooth: super::super::MobNbt = fastnbt::from_bytes(
            &item_defaults("alexsmobs:bone_serpent_tooth", "minecraft:bone").unwrap(),
        )
        .unwrap();
        let Value::Compound(components) = &tooth["components"] else {
            panic!("expected components");
        };
        let Value::Compound(resistance) = &components["minecraft:damage_resistant"] else {
            panic!("expected resistance");
        };
        assert_eq!(
            resistance["types"],
            Value::String("#minecraft:is_fire".into())
        );
        let elytra: super::super::MobNbt = fastnbt::from_bytes(
            &item_defaults("alexsmobs:tarantula_hawk_elytra", "minecraft:elytra").unwrap(),
        )
        .unwrap();
        let Value::Compound(components) = &elytra["components"] else {
            panic!("expected components");
        };
        assert_eq!(components["minecraft:max_damage"], Value::Int(800));
        let Value::List(modifiers) = &components["minecraft:attribute_modifiers"] else {
            panic!("expected modifiers");
        };
        let Value::Compound(armor) = &modifiers[0] else {
            panic!("expected armor");
        };
        assert_eq!(armor["amount"], Value::Double(3.));
        assert_eq!(armor["slot"], Value::String("chest".into()));
    }

    #[test]
    fn constriction_obeys_grace_period_and_health_caps() {
        let mut state = AttackState {
            victim: Some([3; 16]),
            started: 100,
            ..Default::default()
        };
        assert!(!constriction_due(&state, 139));
        assert!(constriction_due(&state, 140));
        state.last_damage_tick = 140;
        assert!(!constriction_due(&state, 140));
        assert!(!constriction_due(&state, 159));
        assert!(constriction_due(&state, 160));
        assert_eq!(constriction_damage(1.), 4.);
        assert_eq!(constriction_damage(40.), 10.);
        assert_eq!(constriction_damage(100.), 12.5);
        assert_eq!(AttackState::decode(&state.encode()).victim, state.victim);
        state.clear();
        assert!(state.victim.is_none());
    }

    #[test]
    fn release_spawn_pool_defaults() {
        assert_eq!(
            SPECIES
                .iter()
                .map(|s| (s.kind, s.weight, s.group))
                .collect::<Vec<_>>(),
            [
                (ANACONDA, 12, (1, 1)),
                (KOMODO, 16, (1, 2)),
                (TOAD, 30, (5, 5)),
                (HAWK, 6, (1, 1)),
                (SERPENT, 8, (1, 1)),
            ]
        );
        assert!(!HAWK_BIOMES.contains(&"#minecraft:is_badlands"));
        assert!(!KOMODO_BIOMES.contains(&"minecraft:bamboo_jungle"));
    }
}
