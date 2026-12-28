//! Quark 4.1-490 Toretoise. The shell is a regenerating block loot source.
mod model;
mod piston;

use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::{self, MobNavigator},
    content::{self, Difficulty, World, WorldExtension},
    effects::SOUND_NEUTRAL,
    entities::{
        self, ENTITY_ALIVE, ENTITY_LIVING, ENTITY_NON_LIVING, ENTITY_PLAYER, EntitiesExtension,
        Entity,
    },
    equipment::SpawnRandom,
    interaction::{UseMob, UseResult},
    mob_ai::{self, MobAiExtension, native_goal_kind},
    mobs::{self, SpawnCheck},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::shared::{self, HOST, Habitat, Host, setting};
use crate::{change_count, item_id, world_generation};

pub(super) const ID: &str = "quark:toretoise";
const ORES: [&str; 5] = ["coal", "iron", "redstone", "lapis", "copper"];
const ANGER_TIME: u8 = 20;
const ANGRY: &str = "quark:entity.toretoise.angry";
const HARVEST: &str = "quark:entity.toretoise.harvest";
const EAT: &str = "quark:entity.toretoise.eat";
const SATIATED: &str = "quark:entity.toretoise.eat_satiated";
const REGROW: &str = "quark:entity.toretoise.regrow";

struct Config {
    habitat: Habitat,
    foods: Vec<String>,
    chance: i32,
    cooldown: i32,
}

fn configured_cooldown(value: &Value) -> i32 {
    // The release stores the signed cooldown as configured. Only positive
    // saved values count down; negative values remain nonzero.
    setting(value, "cooldownTicks", 1200)
}

static CONFIG: OnceLock<Config> = OnceLock::new();

#[derive(Default, Debug, Serialize, Deserialize, PartialEq, Eq, Clone, Copy)]
#[serde(default, rename_all = "camelCase")]
struct State {
    tamed: bool,
    ore_type: u8,
    eat_cooldown: i32,
    angery_ticks: u8,
}

impl State {
    fn read(bytes: &[u8]) -> Option<Self> {
        if bytes.is_empty() {
            return Some(Self::default());
        }
        let state: Self = serde_json::from_slice(bytes).ok()?;
        (usize::from(state.ore_type) <= ORES.len()).then_some(state)
    }

    fn save(&self, host: &Host, mob: Entity<'_>) -> bool {
        serde_json::to_vec(self).is_ok_and(|bytes| host.mobs.set_state(mob, &bytes))
    }

    fn ore(&self) -> Option<&'static str> {
        ORES.get(usize::from(self.ore_type).checked_sub(1)?)
            .copied()
    }

    fn shell(&self, host: &Host, world: World<'_>, mob: Entity<'_>) {
        // Quark extends only the top of the box. Its eyes do not move.
        mob.set_mob_dimensions([2., if self.ore_type == 0 { 1. } else { 1.4 }, 0.85]);
        host.presentation
            .set_mob_overlay(world, mob, self.ore().unwrap_or(""));
    }

    fn feed(&mut self, chance: i32, cooldown: i32, mut roll: impl FnMut(i32) -> i32) {
        if !self.tamed {
            self.tamed = true;
        } else if self.eat_cooldown == 0 && self.ore_type == 0 && chance > 0 && roll(chance) == 0 {
            self.ore_type = (roll(ORES.len() as i32) + 1) as u8;
            self.eat_cooldown = cooldown;
        }
    }
}

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    mobs::require_environment()?;
    entities::require()?.require_extension(EntitiesExtension::Carriers)?;
    content::require()?.require_extension(WorldExtension::BlockEntities)?;
    mob_ai::require()?.require_extension(MobAiExtension::AquaticControl)
}

pub(super) fn register(reg: &mut Registry<'_>, value: &Value) -> Result<(), RegistrationError> {
    let missing = RegistrationError::InvalidDefinition;
    let host = HOST.get().ok_or(missing)?;
    shared::register(reg, ID)?;
    let env = mobs::require_environment().map_err(|_| missing)?;
    env.set_pushed_by_fluids(reg, ID, false)?;
    env.set_fire_immune(reg, ID)?;
    host.mobs.on_spawn_context(reg, ID, spawned)?;
    host.ai.configure_navigator(reg, ID, MobNavigator::Ground)?;
    let mut foods = world_generation::strings(&value["foods"], &["minecraft:glow_berries"]);
    // The release filters unresolved item IDs out of the ingredient.
    foods.retain(|food| {
        host.ai
            .add_vanilla_tempt(reg, ID, food, 1, 1.25, false)
            .is_ok()
    });
    host.ai
        .add_navigation_goal(reg, ID, native_goal_kind::WANDER, 3, 1.)?;
    host.effects.mob_sounds(
        reg,
        ID,
        "quark:entity.toretoise.idle",
        "quark:entity.toretoise.hurt",
        "quark:entity.toretoise.die",
        abi::BLOCK_STEP_SOUND,
    )?;
    let habitat = Habitat::register(
        reg,
        ID,
        "quark:prevents_toretoise_spawns",
        value,
        [120, 2, 4],
    )?;
    CONFIG
        .set(Config {
            habitat,
            foods,
            chance: setting(value, "regrowChance", 3).max(0),
            cooldown: configured_cooldown(value),
        })
        .map_err(|_| RegistrationError::DuplicateId)
}

pub(super) fn can_spawn(world: World<'_>, spawn: &SpawnCheck<'_>, floor: u32) -> bool {
    CONFIG
        .get()
        .is_some_and(|config| config.habitat.permits(world, spawn, floor, true))
}

fn spawned(world: World<'_>, mob: Entity<'_>, _: u32, mut random: SpawnRandom<'_>) {
    if let (Some(host), Some(ore)) = (HOST.get(), random.below(ORES.len() as u32)) {
        let state = State {
            ore_type: ore as u8 + 1,
            ..State::default()
        };
        if state.save(host, mob) {
            state.shell(host, world, mob);
        }
    }
}

pub(super) fn interact(host: &Host, click: &mut UseMob<'_>, mob: Entity<'_>) -> UseResult {
    let (Some(config), Some(raw), Some(view)) = (CONFIG.get(), click.stack.read(), mob.view())
    else {
        return UseResult::Pass;
    };
    if !item_id(&raw).is_some_and(|id| config.foods.contains(&id))
        || mob.flags() & ENTITY_ALIVE == 0
    {
        return UseResult::Pass;
    }
    let Some(before) = host.mobs.state(mob) else {
        return UseResult::Fail;
    };
    let Some(mut state) = State::read(&before) else {
        return UseResult::Fail;
    };
    let previous = state;
    let world = click.world;
    state.feed(config.chance, config.cooldown, |bound| {
        world.random_int(bound).unwrap_or(0)
    });
    if state != previous {
        let Ok(after) = serde_json::to_vec(&state) else {
            return UseResult::Fail;
        };
        let committed = if click.creative {
            host.mobs.set_state(mob, &after)
        } else {
            change_count(&raw, -1).is_some_and(|remaining| {
                click.compare_hand_entity(&raw, &remaining, &before, &after)
            })
        };
        if !committed {
            return UseResult::Fail;
        }
    } else if !click.creative {
        click.stack.shrink(1);
    }
    let sound = if previous.eat_cooldown == 0 {
        EAT
    } else {
        SATIATED
    };
    let volume = 0.5 + 0.5 * world.random_int(2).unwrap_or(0) as f32;
    let pitch =
        1. + (world.random_float().unwrap_or(0.) - world.random_float().unwrap_or(0.)) * 0.2;
    host.effects
        .play_sound(world, view.position, sound, SOUND_NEUTRAL, volume, pitch);
    host.mobs.heal(mob, 8.);
    if !previous.tamed {
        host.mobs.make_persistent(mob);
        host.effects
            .particles(world, "minecraft:heart", view.position, [0.5; 3], 0., 20);
    } else if previous.ore_type != state.ore_type {
        state.shell(host, world, mob);
        let [x, y, z] = view.position;
        host.effects
            .particles(world, "minecraft:cloud", [x, y + 0.5, z], [0.6; 3], 0., 100);
        host.effects
            .play_sound(world, view.position, REGROW, SOUND_NEUTRAL, 10., 0.7);
    }
    UseResult::Success
}

pub(super) fn hurt(host: &Host, world: World<'_>, mob: Entity<'_>) -> bool {
    let Some((_, direct)) = host.ai.damage_source().filter(|(_, direct)| *direct >= 0) else {
        return true;
    };
    host.entities
        .with_entity(world, direct, |attacker| {
            let Some(view) = attacker.view().filter(|v| v.kind & ENTITY_LIVING != 0) else {
                return true;
            };
            let Some(mut state) = host.mobs.state(mob).as_deref().and_then(State::read) else {
                return true;
            };
            if state.ore_type != 0
                && host
                    .equipment
                    .living_held_item(attacker, true)
                    .is_some_and(|id| host.tags.contains("item", "minecraft:pickaxes", &id))
            {
                let Some(tool) = host.equipment.living_held_stack(attacker, true) else {
                    return false;
                };
                let player = view.kind & ENTITY_PLAYER != 0;
                let luck = if player {
                    attacker.attribute_value("minecraft:luck").unwrap_or(0.) as f32
                } else {
                    0.
                };
                if harvest(host, world, mob, &mut state, &tool, luck) && player {
                    attacker.player_damage_held_item(1);
                    host.mobs.award_advancement(
                        attacker,
                        "quark:content/mine_toretoise",
                        "mine_toretoise",
                    );
                    if state.tamed {
                        host.mobs.award_advancement(
                            attacker,
                            "quark:content/mine_fed_toretoise",
                            "mine_fed_toretoise",
                        );
                    }
                }
                return false;
            }
            if state.angery_ticks == 0 {
                state.angery_ticks = ANGER_TIME;
                if state.save(host, mob) {
                    remember_aggressor(mob.id(), direct);
                }
            }
            true
        })
        .unwrap_or(true)
}

fn harvest(
    host: &Host,
    world: World<'_>,
    mob: Entity<'_>,
    state: &mut State,
    tool: &[u8],
    luck: f32,
) -> bool {
    let (Some(ore), Some(view)) = (state.ore(), mob.view()) else {
        return false;
    };
    let table = format!("quark:toretoise/{ore}");
    let Some(stacks) = host.loot.roll_gift(mob, &table, Some(tool), luck) else {
        return false;
    };
    state.ore_type = 0;
    if !state.save(host, mob) {
        return false;
    }
    state.shell(host, world, mob);
    host.effects
        .play_sound(world, view.position, HARVEST, SOUND_NEUTRAL, 1., 0.6);
    world.emit_game_event("minecraft:entity_interact", view.position, Some(mob.id()));
    let [x, y, z] = view.position;
    for stack in stacks {
        shared::drop_stack(host, world, [x, y + 1.2, z], &stack);
    }
    true
}

// Entity IDs are local to a server session. Quark saves the countdown but
// forgets the attacker on unload, so never put one in the saved state.
static AGGRESSORS: std::sync::Mutex<std::collections::BTreeMap<i32, (u64, i32)>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

fn remember_aggressor(mob: i32, attacker: i32) {
    let now = moddedmc_api::tick_count();
    let mut attackers = AGGRESSORS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    attackers.retain(|_, (tick, _)| now.saturating_sub(*tick) <= u64::from(ANGER_TIME));
    attackers.insert(mob, (now, attacker));
}

/// Keep the existing stomp envelope, but discover every living candidate.
fn stomp_candidates(
    center: [f64; 3],
    query: impl FnOnce([f64; 3], [f64; 3], u32) -> Vec<i32>,
) -> Vec<i32> {
    let [x, y, z] = center;
    let min = [x - 3., y - 1., z - 3.];
    let max = [x + 3., y + 1., z + 3.];
    if !min.into_iter().chain(max).all(f64::is_finite) {
        return Vec::new();
    }
    query(min, max, ENTITY_NON_LIVING)
}

fn stomp(host: &Host, world: World<'_>, mob: Entity<'_>, center: [f64; 3]) {
    host.effects
        .particles(world, "minecraft:cloud", center, [3., 0.5, 3.], 0., 200);
    world.emit_game_event("minecraft:entity_action", center, Some(mob.id()));
    let attacker = AGGRESSORS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .remove(&mob.id())
        .map(|(_, id)| id)
        .filter(|id| host.entities.with_entity(world, *id, |_| ()).is_some())
        .unwrap_or(mob.id());
    let difficulty = world.difficulty().unwrap_or(Difficulty::Normal);
    for id in stomp_candidates(center, |min, max, exclude| {
        host.entities
            .entities_matching(world, min, max, mob.id(), exclude)
    }) {
        host.entities.with_entity(world, id, |target| {
            let Some(view) = target.view().filter(|v| v.kind & ENTITY_LIVING != 0) else {
                return;
            };
            if host.mobs.kind(target) == Some(ID) {
                return;
            }
            if difficulty == Difficulty::Peaceful && view.kind & ENTITY_PLAYER != 0 {
                let mut motion = view.motion;
                motion[1] += 0.25;
                target.change(&abi::EntityChange {
                    mask: entities::SET_MOTION,
                    motion,
                    ..Default::default()
                });
            }
            let source = if id == attacker { mob.id() } else { attacker };
            target.hurt_by(source, "minecraft:mob_attack", 4. + difficulty as u8 as f32);
        });
    }
}

pub(super) fn tick(host: &Host, world: World<'_>, mob: Entity<'_>) {
    let (Some(view), Some(mut state)) = (
        mob.view(),
        host.mobs.state(mob).as_deref().and_then(State::read),
    ) else {
        return;
    };
    if mob.age() == Some(1) {
        // The turtle carrier supplies an amphibious controller even on land.
        host.ai.set_aquatic_control(mob, 0., 0., false);
        if let Ok(goals) = mob_ai::require_goal_control() {
            goals.add(
                mob,
                native_goal_kind::LOOK_AT_ENTITY,
                4,
                6.,
                "minecraft:player",
            );
            goals.add(mob, native_goal_kind::LOOK_AROUND, 5, 1., "");
        }
        state.shell(host, world, mob);
        if state.tamed {
            host.mobs.make_persistent(mob);
        }
    }
    let before = state;
    if state.eat_cooldown > 0 {
        state.eat_cooldown -= 1;
    }
    if state.angery_ticks > 0 && mob.flags() & ENTITY_ALIVE != 0 {
        state.angery_ticks -= 1;
        if view.on_ground {
            match state.angery_ticks {
                3 => {
                    host.effects
                        .play_sound(world, view.position, ANGRY, SOUND_NEUTRAL, 1., 0.2);
                }
                0 => {
                    // The original offsets the stomp by half the width on both axes.
                    let [x, y, z] = view.position;
                    let half_width = mob
                        .body()
                        .map_or(1., |body| (body.max[0] - body.min[0]) * 0.5);
                    stomp(host, world, mob, [x + half_width, y, z + half_width]);
                }
                _ => {}
            }
        }
    }
    if state != before {
        state.save(host, mob);
    }
    if state.ore_type != 0
        && piston::mining(host, world, mob)
        && let Ok(tool) =
            fastnbt::to_bytes(&fastnbt::nbt!({"id":"minecraft:iron_pickaxe","count":1}))
    {
        harvest(host, world, mob, &mut state, &tool, 0.);
    }
    model::animate(host, world, mob, view.position, state.angery_ticks);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stomp_candidates_keep_the_existing_envelope_and_late_living_actors() {
        let candidates = stomp_candidates([-3.5, 45., 2.25], |min, max, exclude| {
            assert_eq!(min, [-6.5, 44., -0.75]);
            assert_eq!(max, [-0.5, 46., 5.25]);
            assert_eq!(exclude, ENTITY_NON_LIVING);
            (0..300).collect()
        });
        assert_eq!(candidates.len(), 300);
        assert_eq!(candidates[299], 299);
    }

    #[test]
    fn stomp_candidates_refuse_nonfinite_bounds_without_querying() {
        for center in [[f64::NAN, 0., 0.], [0., f64::INFINITY, 0.]] {
            let candidates = stomp_candidates(center, |_, _, _| panic!("bad bounds"));
            assert!(candidates.is_empty());
        }
    }

    #[test]
    fn cooldown_config_keeps_signed_values_and_existing_invalid_defaults() {
        for ticks in [i32::MIN, -12, -1, 0, 1, 1200, i32::MAX] {
            assert_eq!(
                configured_cooldown(&serde_json::json!({"cooldownTicks": ticks})),
                ticks
            );
        }
        for value in [
            serde_json::json!({}),
            serde_json::json!({"cooldownTicks": null}),
            serde_json::json!({"cooldownTicks": 1.5}),
            serde_json::json!({"cooldownTicks": "0"}),
            serde_json::json!({"cooldownTicks": 2147483648_i64}),
            serde_json::json!({"cooldownTicks": -2147483649_i64}),
        ] {
            assert_eq!(configured_cooldown(&value), 1200);
        }
    }

    #[test]
    fn signed_negative_cooldown_survives_save_and_blocks_another_regrowth() {
        let mut state = State {
            tamed: true,
            ..State::default()
        };
        let cooldown = configured_cooldown(&serde_json::json!({"cooldownTicks": -7}));
        state.feed(3, cooldown, |bound| if bound == 3 { 0 } else { 4 });
        assert_eq!(state.ore(), Some("copper"));
        assert_eq!(state.eat_cooldown, -7);

        // A later harvest leaves the signed cooldown intact.
        state.ore_type = 0;
        let bytes = serde_json::to_vec(&state).unwrap();
        let mut restored = State::read(&bytes).unwrap();
        assert_eq!(restored.eat_cooldown, -7);
        restored.feed(3, cooldown, |_| unreachable!());
        assert_eq!(restored.ore(), None);
        assert_eq!(restored.eat_cooldown, -7);
    }

    #[test]
    fn first_feed_tames_then_only_a_successful_regrowth_starts_the_cooldown() {
        let mut state = State::default();
        state.feed(3, 1200, |_| unreachable!());
        assert!(state.tamed);
        assert_eq!(state.ore(), None);
        state.feed(3, 1200, |_| 1);
        assert_eq!(state.eat_cooldown, 0);
        state.feed(3, 1200, |bound| if bound == 3 { 0 } else { 4 });
        assert_eq!(state.ore(), Some("copper"));
        assert_eq!(state.eat_cooldown, 1200);
        state.ore_type = 0;
        state.feed(3, 1200, |_| unreachable!());
        assert_eq!(state.ore(), None);
        state.eat_cooldown = 0;
        state.feed(0, 1200, |_| unreachable!());
        assert_eq!(state.ore(), None);
    }
}
