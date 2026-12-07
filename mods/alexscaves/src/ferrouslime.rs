//! The Ferrouslime's flying controller, goals and colony state.

use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{World, WorldExtension},
    effects::{self, SOUND_HOSTILE},
    entities::{self, ENTITY_ALIVE, EntitiesExtension, Entity},
    equipment::SpawnRandom,
    mob_ai::{self, Goal, MobAi, MobAiExtension, goal_control, goal_phase, native_goal_kind},
    mobs::{
        self, MobMoveTarget, Mobs, MobsExtension, Spawn, SpawnCategory, SpawnCheck, SpawnLocation,
    },
};
use serde::{Deserialize, Serialize};

pub(crate) const ID: &str = "alexscaves:ferrouslime";
const MELEE: u64 = 1;
const FORM: u64 = 2;
const STROLL: u64 = 3;
const MERGE_DURATION: u8 = 5;
const MERGE_COOLDOWN: u16 = 600;
const SPLIT_COOLDOWN: u16 = 1200;
const ATTACK_DURATION: u8 = 10;
const DEATH_DURATION: u8 = 20;
const SIZE_CAP: f32 = 3.2;
const MAGNETIZING: &str = "alexscaves:magnetizing";
const MAX_HEALTH: &str = "minecraft:max_health";
const ATTACK_DAMAGE: &str = "minecraft:attack_damage";

#[derive(Deserialize, Serialize)]
#[serde(default)]
struct State {
    heads: u32,
    merge_progress: u8,
    merge_pending: bool,
    merge_cooldown: u16,
    merge_search: i16,
    partner: Option<[u8; 16]>,
    attack_ticks: u8,
    attack_progress: u8,
    melee_cooldown: u8,
    no_move_time: u16,
    slide_stop: u8,
    slide_axis: Option<usize>,
    stroll: Option<[f64; 3]>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            heads: 1,
            merge_progress: MERGE_DURATION,
            merge_pending: false,
            merge_cooldown: 0,
            merge_search: 0,
            partner: None,
            attack_ticks: 0,
            attack_progress: 0,
            melee_cooldown: 0,
            no_move_time: 0,
            slide_stop: 0,
            slide_axis: None,
            stroll: None,
        }
    }
}

impl State {
    fn read(mobs: Mobs, entity: Entity<'_>) -> Self {
        mobs.state(entity)
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    fn write(&self, mobs: Mobs, entity: Entity<'_>) -> bool {
        serde_json::to_vec(self).is_ok_and(|bytes| mobs.set_state(entity, &bytes))
    }

    fn size(&self) -> f32 {
        let progress = f32::from(self.merge_progress) / f32::from(MERGE_DURATION);
        let smooth = self.heads.saturating_sub(1) as f32 + progress;
        ((smooth.ln() + 1.0) * 1.2).min(SIZE_CAP)
    }

    fn set_heads(&mut self, heads: u32) {
        if heads != self.heads {
            self.heads = heads;
            self.merge_progress = 0;
            self.merge_pending = true;
        }
    }

    fn attack(&self) -> f32 {
        self.heads.saturating_mul(2).clamp(2, 10) as f32
    }
}

pub(crate) fn require(content: moddedmc_api::content::Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::MonsterSpawnDark)?;
    content.require_extension(WorldExtension::Random)?;
    let mobs = mobs::require()?;
    for extension in [
        MobsExtension::SpawnContext,
        MobsExtension::DeathTicks,
        MobsExtension::Taming,
    ] {
        mobs.require_extension(extension)?;
    }
    for extension in [EntitiesExtension::Movement, EntitiesExtension::Carriers] {
        entities::require()?.require_extension(extension)?;
    }
    let ai = mob_ai::require()?;
    for extension in [
        MobAiExtension::Combat,
        MobAiExtension::NavigatorSelection,
        MobAiExtension::RandomGroundPosition,
    ] {
        ai.require_extension(extension)?;
    }
    mob_ai::require_goal_control()?;
    mobs::require_health()?.require_attributes()?;
    mobs::require_behavior()?;
    mobs::require_lifecycle()?;
    mobs::require_loot()?;
    let fx = effects::require()?;
    fx.require_mob_sounds()?;
    fx.require_effect_veto()
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let mobs = mobs::require().map_err(missing)?;
    let ai = mob_ai::require().map_err(missing)?;
    let behavior = mobs::require_behavior().map_err(missing)?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        registry,
        ID,
        mobs::carrier_behavior::SLIME,
        Some(tick),
        None,
    )?;
    behavior.configure_move_control(registry, ID, move_control)?;
    behavior.set_experience_reward(registry, ID, 1)?;
    ai.replace_goals(registry, ID)?;
    ai.configure_navigator(registry, ID, abi::MobNavigator::Flying)?;
    ai.on_goal(goal)?;
    for (key, priority) in [(MELEE, 1), (FORM, 2), (STROLL, 2)] {
        ai.add_goal(
            registry,
            &Goal {
                kind: ID,
                key,
                priority,
                controls: goal_control::MOVE | goal_control::REDUCED_TICK,
            },
        )?;
    }
    ai.on_hurt(registry, ID, |_, _, source, _| source != "minecraft:fall")?;
    mobs.on_spawn_context(registry, ID, spawned)?;
    mobs.on_death(registry, ID, death)?;
    mobs.on_death_tick(registry, ID, death_tick)?;
    mobs.add_spawn(
        registry,
        &Spawn {
            kind: ID,
            biomes: "alexscaves:magnetic_caves",
            category: SpawnCategory::Monster,
            weight: 200,
            min_count: 1,
            max_count: 2,
            location: SpawnLocation::OnGround,
            carrier_rules: false,
        },
        spawn_rule,
    )?;
    let fx = effects::require().map_err(missing)?;
    fx.on_effect(registry, ID, |_, _, effect, _, _| effect != MAGNETIZING)?;
    fx.mob_sounds(
        registry,
        ID,
        "",
        "alexscaves:ferrouslime_hurt",
        "alexscaves:ferrouslime_death",
        "",
    )
}

fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    check.kind == ID && world.monster_spawn_dark(check.position) == Some(true)
}

fn spawned(_world: World<'_>, mob: Entity<'_>, _reason: u32, mut random: SpawnRandom<'_>) {
    let Ok(mobs) = mobs::require() else { return };
    let mut state = State::default();
    state.set_heads(1 + random.below(2).unwrap_or_default());
    state.write(mobs, mob);
    mobs.set_no_gravity(mob, true);
}

fn install_native_goals(mob: Entity<'_>) {
    let Ok(goals) = mob_ai::require_goal_control() else {
        return;
    };
    for (goal, priority, speed, target) in [
        (native_goal_kind::SWIM, 0, 1.0, ""),
        (native_goal_kind::LOOK_AT_ENTITY, 3, 8.0, "minecraft:player"),
        (native_goal_kind::LOOK_AROUND, 3, 1.0, ""),
        (native_goal_kind::REVENGE, 1, 1.0, ""),
        (native_goal_kind::ACTIVE_TARGET, 2, 1.0, "minecraft:player"),
    ] {
        goals.add(mob, goal, priority, speed, target);
    }
}

fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(mobs), Ok(ai), Ok(entities), Some(view)) = (
        mobs::require(),
        mob_ai::require(),
        entities::require(),
        mob.view(),
    ) else {
        return;
    };
    if mob.age() == Some(1) {
        install_native_goals(mob);
        mobs.set_no_gravity(mob, true);
    }
    let mut state = State::read(mobs, mob);
    if state.merge_pending {
        advance_merge(mob, mobs, &mut state);
    }
    mob.change(&abi::EntityChange {
        mask: abi::SET_HEAD_YAW,
        head_yaw: view.yaw,
        ..Default::default()
    });
    let mut target_alive = false;
    if let Some(target) = ai.target(mob) {
        entities.with_entity(world, target, |target| {
            target_alive = target.flags() & ENTITY_ALIVE != 0;
            if state.attack_ticks == 0
                && state.attack_progress >= 3
                && target.view().is_some_and(|target| {
                    distance_squared(view.position, target.position)
                        < f64::from(state.size()).powi(2)
                })
            {
                target.hurt_by(
                    mob.id(),
                    "minecraft:mob_attack",
                    4.0 + 2.0 * state.heads as f32,
                );
            }
        });
    }
    if state.attack_ticks > 0 {
        state.attack_ticks -= 1;
        state.attack_progress = (state.attack_progress + 1).min(5);
    } else {
        state.attack_progress = state.attack_progress.saturating_sub(1);
    }
    if target_alive {
        if len_squared(view.motion) < 0.1_f64.powi(2) {
            state.no_move_time = state.no_move_time.saturating_add(1);
        } else {
            state.no_move_time = 0;
        }
        if state.no_move_time > 40 && state.merge_cooldown == 0 && split(world, mob, &state) {
            mob.discard();
            return;
        }
    }
    state.merge_cooldown = state.merge_cooldown.saturating_sub(1);
    state.write(mobs, mob);
}

fn advance_merge(mob: Entity<'_>, mobs: Mobs, state: &mut State) {
    let Ok(health) = mobs::require_health() else {
        return;
    };
    health.set_attribute(mob, "minecraft:scale", f64::from(state.size()));
    if state.merge_progress < MERGE_DURATION {
        state.merge_progress += 1;
        return;
    }
    health.set_attribute(
        mob,
        MAX_HEALTH,
        f64::from(state.heads.saturating_mul(10).clamp(10, 100)),
    );
    health.set_attribute(mob, ATTACK_DAMAGE, f64::from(state.attack()));
    if let Some((current, max)) = mobs.health(mob)
        && current < max
    {
        mobs.heal(mob, (max - current).ceil());
    }
    state.merge_pending = false;
}

fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(mobs), Ok(ai), Some(view)) = (mobs::require(), mob_ai::require(), mob.view()) else {
        return false;
    };
    let mut state = State::read(mobs, mob);
    let answer = match key {
        MELEE => melee(phase, ai, world, mob, view.position, &mut state),
        FORM => form(phase, ai, world, mob, view.position, &mut state),
        STROLL => stroll(phase, ai, world, mob, &mut state),
        _ => return false,
    };
    state.write(mobs, mob);
    answer
}

fn melee(
    phase: u32,
    ai: MobAi,
    world: World<'_>,
    mob: Entity<'_>,
    position: [f64; 3],
    state: &mut State,
) -> bool {
    if phase == goal_phase::STOP {
        state.melee_cooldown = 0;
        return true;
    }
    let Ok(entities) = entities::require() else {
        return false;
    };
    let Some(id) = ai.target(mob) else {
        return false;
    };
    entities
        .with_entity(world, id, |target| {
            let Some(view) = target.view().filter(|_| target.flags() & ENTITY_ALIVE != 0) else {
                return false;
            };
            if phase != goal_phase::TICK {
                return true;
            }
            ai.walk_to(mob, view.position, 1.0);
            let eye = target.body().map_or(view.position, |body| {
                [
                    view.position[0],
                    body.min[1] + (body.max[1] - body.min[1]) * 0.85,
                    view.position[2],
                ]
            });
            ai.look_at(mob, eye);
            if state.melee_cooldown == 0
                && distance_squared(position, view.position)
                    < (1.0 + f64::from(state.size())).powi(2)
                && ai.can_see(mob, target)
            {
                state.attack_ticks = ATTACK_DURATION;
                ai.attack_equipped(world, mob, id, state.attack());
                state.melee_cooldown = ATTACK_DURATION;
            }
            state.melee_cooldown = state.melee_cooldown.saturating_sub(1);
            true
        })
        .unwrap_or(false)
}

fn form(
    phase: u32,
    ai: MobAi,
    world: World<'_>,
    mob: Entity<'_>,
    position: [f64; 3],
    state: &mut State,
) -> bool {
    if state.merge_cooldown != 0 || mob.flags() & ENTITY_ALIVE == 0 {
        return false;
    }
    let (Ok(mobs), Ok(entities)) = (mobs::require(), entities::require()) else {
        return false;
    };
    if phase == goal_phase::CAN_START {
        let cooldown = state.merge_search;
        state.merge_search -= 1;
        if cooldown >= 0 {
            return false;
        }
        state.merge_search = if ai.target(mob).is_none() { 100 } else { 20 };
        let Some(body) = mob.body() else { return false };
        state.partner = entities
            .entities_matching(
                world,
                body.min.map(|p| p - 30.0),
                body.max.map(|p| p + 30.0),
                mob.id(),
                0,
            )
            .into_iter()
            .filter_map(|id| {
                entities
                    .with_entity(world, id, |other| {
                        let view = other.view()?;
                        can_form(mobs, other).then(|| {
                            mobs.uuid(other)
                                .map(|uuid| (uuid, distance_squared(position, view.position)))
                        })?
                    })
                    .flatten()
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(uuid, _)| uuid);
        return state.partner.is_some();
    }
    let Some(id) = state.partner.and_then(|uuid| mobs.by_uuid(world, &uuid)) else {
        return false;
    };
    entities
        .with_entity(world, id, |other| {
            let Some(view) = other.view().filter(|_| can_form(mobs, other)) else {
                return false;
            };
            let distance = distance_squared(position, view.position);
            if phase == goal_phase::CONTINUE {
                return distance < 32.0_f64.powi(2);
            }
            if phase == goal_phase::TICK {
                ai.walk_to(mob, view.position, 1.0);
                let width =
                    |mob: Entity<'_>| mob.body().map_or(0.0, |body| body.max[0] - body.min[0]);
                let merge_distance = 0.5 + (width(mob) + width(other)) / 2.0;
                if distance <= merge_distance.powi(2) {
                    let heads = State::read(mobs, other).heads;
                    if other.discard() {
                        state.set_heads(state.heads.saturating_add(heads));
                        state.merge_cooldown = MERGE_COOLDOWN;
                        state.partner = None;
                        if let Ok(fx) = effects::require() {
                            fx.play_sound(
                                world,
                                position,
                                "alexscaves:ferrouslime_combine",
                                SOUND_HOSTILE,
                                1.0,
                                1.0,
                            );
                        }
                    }
                }
            }
            true
        })
        .unwrap_or(false)
}

fn can_form(mobs: Mobs, other: Entity<'_>) -> bool {
    other.flags() & ENTITY_ALIVE != 0
        && mobs.kind(other) == Some(ID)
        && State::read(mobs, other).merge_cooldown == 0
}

fn stroll(phase: u32, ai: MobAi, world: World<'_>, mob: Entity<'_>, state: &mut State) -> bool {
    match phase {
        goal_phase::CAN_START => {
            if world.random_int(20) != Some(0) {
                return false;
            }
            state.stroll = ai.random_ground_position(mob, 10, 7, false);
            state.stroll.is_some()
        }
        goal_phase::START => state
            .stroll
            .is_some_and(|target| ai.walk_to(mob, target, 1.0)),
        goal_phase::CONTINUE => ai.navigating(mob),
        goal_phase::STOP => {
            ai.stop(mob);
            state.stroll = None;
            true
        }
        _ => true,
    }
}

fn move_control(world: World<'_>, mob: Entity<'_>, wanted: Option<MobMoveTarget>) -> bool {
    let (Ok(mobs), Ok(ai), Some(wanted), Some(view), Some(body)) = (
        mobs::require(),
        mob_ai::require(),
        wanted,
        mob.view(),
        mob.body(),
    ) else {
        return true;
    };
    let mut state = State::read(mobs, mob);
    if state.slide_stop == 0 {
        let center = block_pos([
            view.position[0],
            (body.min[1] + body.max[1]) / 2.0,
            view.position[2],
        ]);
        state.slide_axis = slide_axis(world, center, block_pos(wanted.position));
        state.slide_stop = 6;
    } else {
        state.slide_stop -= 1;
    }
    let mut delta = std::array::from_fn(|axis| wanted.position[axis] - view.position[axis]);
    if let Some(axis) = state.slide_axis
        && mob.horizontal_collision() == Some(false)
    {
        for (index, offset) in delta.iter_mut().enumerate() {
            if index != axis {
                *offset = 0.0;
            }
        }
    }
    let distance = len_squared(delta).sqrt();
    if distance >= 0.5 {
        let motion = delta.map(|offset| offset * (wanted.speed * 0.25 / distance));
        let width = (0..3)
            .map(|axis| body.max[axis] - body.min[axis])
            .sum::<f64>()
            / 3.0;
        let turn = distance >= width && ai.target(mob).is_none();
        mob.change(&abi::EntityChange {
            mask: abi::SET_MOTION | if turn { abi::SET_YAW } else { 0 },
            motion,
            yaw: -motion[0].atan2(motion[2]).to_degrees() as f32,
            ..Default::default()
        });
    }
    state.write(mobs, mob);
    true
}

fn slide_axis(world: World<'_>, center: Pos, target: Pos) -> Option<usize> {
    static AIR: OnceLock<[Option<u32>; 3]> = OnceLock::new();
    let content = crate::CONTENT.get()?;
    let air = AIR.get_or_init(|| {
        ["minecraft:air", "minecraft:cave_air", "minecraft:void_air"].map(|id| content.state(id))
    });
    let coordinates = [center.x, center.y, center.z];
    let target = [target.x, target.y, target.z].map(f64::from);
    let distance = distance_squared(coordinates.map(f64::from), target);
    let offsets = [(1, -1), (1, 1), (2, -1), (2, 1), (0, -1), (0, 1)];
    offsets
        .into_iter()
        .filter_map(|(axis, step)| {
            let mut next = coordinates;
            next[axis] += step;
            let [x, y, z] = next;
            let mut state = [abi::UNLOADED_STATE];
            (distance_squared(next.map(f64::from), target) < distance
                && world.read(&[Pos { x, y, z }], &mut state)
                && air.contains(&Some(state[0])))
            .then_some(axis)
        })
        .next_back()
}

fn death(_: World<'_>, mob: Entity<'_>) {
    if let (Ok(mobs), Ok(loot)) = (mobs::require(), mobs::require_loot())
        && State::read(mobs, mob).heads > 1
    {
        loot.suppress(mob);
    }
}

fn death_tick(world: World<'_>, mob: Entity<'_>, age: u8) {
    if age == DEATH_DURATION
        && let Ok(mobs) = mobs::require()
    {
        split(world, mob, &State::read(mobs, mob));
    }
}

fn split(world: World<'_>, parent: Entity<'_>, state: &State) -> bool {
    if state.heads < 2 {
        return false;
    }
    let (Ok(entities), Ok(mobs), Some(view)) =
        (entities::require(), mobs::require(), parent.view())
    else {
        return false;
    };
    let left = state.heads / 2;
    let Some(first) = mobs.spawn(world, ID, view.position) else {
        return false;
    };
    let Some(second) = mobs.spawn(world, ID, view.position) else {
        entities.with_entity(world, first, |child| child.discard());
        return false;
    };
    for (child, heads) in [(first, left), (second, state.heads - left)] {
        entities.with_entity(world, child, |child| {
            let mut state = State {
                merge_cooldown: SPLIT_COOLDOWN,
                ..Default::default()
            };
            state.set_heads(heads);
            state.write(mobs, child);
            mobs.set_no_gravity(child, true);
            child.change(&abi::EntityChange {
                mask: abi::SET_YAW | abi::SET_BODY_YAW,
                yaw: view.head_yaw,
                body_yaw: view.head_yaw,
                ..Default::default()
            });
        });
    }
    true
}

fn block_pos(position: [f64; 3]) -> Pos {
    let [x, y, z] = position.map(|value| value.floor() as i32);
    Pos { x, y, z }
}

fn len_squared(vector: [f64; 3]) -> f64 {
    vector.into_iter().map(|axis| axis * axis).sum()
}

fn distance_squared(a: [f64; 3], b: [f64; 3]) -> f64 {
    len_squared(std::array::from_fn(|i| a[i] - b[i]))
}
