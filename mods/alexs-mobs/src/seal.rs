//! Alex's Mobs 1.22.9 seal.
use super::{pack2_items as items, random};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, container_loot,
    content::{self, World, WorldExtension},
    effects,
    entities::{self, Entity},
    interaction::{self, UseMob, UseResult},
    mob_ai::{self, Goal, goal_control, goal_phase, native_goal_kind, native_target_predicate},
    mobs::{self, Mob, MobsExtension, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    stacks, tags,
};

pub const KIND: &str = "alexsmobs:seal";
const BREED: &str = "alexsmobs:seal_breedables";
const OFFERINGS: &str = "alexsmobs:seal_offerings";
pub const BASK: u64 = 0x5345_1001;
pub const WATER: u64 = 0x5345_1002;
pub const PANIC: u64 = 0x5345_1003;
pub const AVOID: u64 = 0x5345_1004;
pub const TEMPT: u64 = 0x5345_1005;
pub const DIVE: u64 = 0x5345_1006;
pub const PICKUP: u64 = 0x5345_1007;

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct State {
    swim: i32,
    basking: bool,
    bask_ticks: u32,
    panic: u32,
    threat: Option<[f64; 3]>,
    destination: Option<[f64; 3]>,
    tempt_delay: u32,
    arctic: bool,
    variant: u8,
    initialized: bool,
    fish_feedings: u8,
    feeder: Option<[u8; 16]>,
    dig_site: Option<[i32; 3]>,
    dig_time: u32,
    reward: Vec<Vec<u8>>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            swim: -1000,
            basking: false,
            bask_ticks: 0,
            panic: 0,
            threat: None,
            destination: None,
            tempt_delay: 0,
            arctic: false,
            variant: 0,
            initialized: false,
            fish_feedings: 0,
            feeder: None,
            dig_site: None,
            dig_time: 0,
            reward: Vec::new(),
        }
    }
}

impl State {
    fn load(mob: Entity<'_>) -> Self {
        mobs::require()
            .ok()
            .and_then(|m| m.state(mob))
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }
    fn save(&self, mob: Entity<'_>) -> bool {
        mobs::require().is_ok_and(|m| serde_json::to_vec(self).is_ok_and(|b| m.set_state(mob, &b)))
    }
}

fn pos(p: [f64; 3]) -> Pos {
    let [x, y, z] = p.map(|v| v.floor() as i32);
    Pos { x, y, z }
}
fn offset(p: Pos, x: i32, y: i32, z: i32) -> Pos {
    Pos {
        x: p.x + x,
        y: p.y + y,
        z: p.z + z,
    }
}
fn center(p: Pos) -> [f64; 3] {
    [p.x as f64 + 0.5, p.y as f64, p.z as f64 + 0.5]
}
fn water(world: World<'_>, p: Pos) -> bool {
    world
        .fluid_id(p)
        .is_some_and(|id| matches!(id.as_str(), "minecraft:water" | "minecraft:flowing_water"))
}
fn wet(world: World<'_>, mob: Entity<'_>) -> bool {
    mob.water_contact().map_or_else(
        || mob.view().is_some_and(|v| water(world, pos(v.position))),
        |v| v.0,
    )
}
fn arctic(world: World<'_>, mob: Entity<'_>) -> bool {
    mob.view().is_some_and(|v| world.in_biome(pos(v.position), "#forge:is_snowy|#c:is_snowy|minecraft:snowy_beach|minecraft:frozen_ocean|minecraft:deep_frozen_ocean").unwrap_or(false))
}
fn spawned(world: World<'_>, mob: Entity<'_>, _: u8, seed: u64, claimed: bool) -> bool {
    let mut s = State::load(mob);
    s.arctic = arctic(world, mob);
    s.variant = (seed % 2) as u8;
    s.initialized = true;
    if claimed
        && random(20) == 0
        && let Ok(m) = mobs::require()
    {
        m.set_age(mob, -24000);
    }
    mob.set_air_supply(4800);
    s.save(mob)
}
fn bred(world: World<'_>, _: Entity<'_>, _: Entity<'_>, baby: Entity<'_>) {
    State {
        arctic: arctic(world, baby),
        initialized: true,
        ..Default::default()
    }
    .save(baby);
}
fn food(id: &str) -> bool {
    items::tagged(BREED, id) || items::tagged(OFFERINGS, id)
}

pub fn interact(click: &mut UseMob<'_>) -> UseResult {
    let (Ok(m), Some(mob), Some(player)) = (mobs::require(), click.mob, click.player) else {
        return UseResult::Pass;
    };
    if click
        .stack
        .read()
        .and_then(|b| items::item(&b))
        .is_some_and(|id| items::tagged(BREED, &id))
        && m.feed_breeding(mob, player, &mut click.stack)
    {
        return UseResult::Success;
    }
    UseResult::Pass
}

pub fn hurt(world: World<'_>, mob: Entity<'_>) {
    let (Ok(m), Ok(es), Ok(ai), Some(v)) = (
        mobs::require(),
        entities::require(),
        mob_ai::require(),
        mob.view(),
    ) else {
        return;
    };
    let threat = ai.last_hurt_by(mob).and_then(|(id, _)| {
        es.with_entity(world, id, |e| e.view().map(|v| v.position))
            .flatten()
    });
    let duration = 100 + random(150) as u32;
    let apply = |e: Entity<'_>| {
        let mut s = State::load(e);
        s.panic = duration;
        s.threat = threat;
        s.basking = false;
        s.bask_ticks = 0;
        s.save(e);
    };
    apply(mob);
    let [x, y, z] = v.position;
    for id in es.entities_in(
        world,
        [x - 15., y - 7.5, z - 15.],
        [x + 15., y + 7.5, z + 15.],
        mob.id(),
    ) {
        es.with_entity(world, id, |e| {
            if m.kind(e) == Some(KIND) && e.flags() & entities::ENTITY_ALIVE != 0 {
                apply(e);
            }
        });
    }
}

pub fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(m), Ok(ai), Ok(es), Some(v)) = (
        mobs::require(),
        mob_ai::require(),
        entities::require(),
        mob.view(),
    ) else {
        return;
    };
    let mut s = State::load(mob);
    if !s.initialized {
        s.initialized = true;
        s.variant = random(2) as u8;
        s.arctic = arctic(world, mob);
        mob.set_air_supply(4800);
    }
    if mob.age() == Some(1)
        && let Ok(g) = mob_ai::require_goal_control()
    {
        for (kind, priority, speed, target) in [
            (native_goal_kind::MELEE_ATTACK, 5, 1., ""),
            (native_goal_kind::RANDOM_SWIMMING, 7, 1., ""),
            (native_goal_kind::LOOK_AROUND, 8, 1., ""),
            (native_goal_kind::LOOK_AT_ENTITY, 8, 6., "minecraft:player"),
        ] {
            g.add(mob, kind, priority, speed, target);
        }
    }
    let wet = wet(world, mob);
    s.swim = if wet {
        s.swim.saturating_add(1)
    } else {
        s.swim.saturating_sub(1)
    };
    s.panic = s.panic.saturating_sub(1);
    s.tempt_delay = s.tempt_delay.saturating_sub(1);
    if s.panic == 0 {
        s.threat = None;
    }
    if !wet {
        mob.set_air_supply(4800);
    }
    if let Some(id) = ai.target(mob) {
        if !es
            .with_entity(world, id, |e| {
                m.kind(e) == Some("alexsmobs:flying_fish")
                    && e.flags() & entities::ENTITY_ALIVE != 0
                    && e.view()
                        .is_some_and(|other| items::distance(v.position, other.position) <= 16.)
            })
            .unwrap_or(false)
        {
            ai.set_target(world, mob, None);
        }
    } else if s.panic == 0
        && random(55) == 0
        && let Some((id, _)) = items::nearest(world, mob, 16., |e| {
            m.kind(e) == Some("alexsmobs:flying_fish")
                && e.flags() & entities::ENTITY_ALIVE != 0
                && mob_ai::require_goal_control().is_ok_and(|g| {
                    let p = g.target_predicates(mob, e.id());
                    p & (native_target_predicate::CAN_ATTACK
                        | native_target_predicate::LINE_OF_SIGHT)
                        == (native_target_predicate::CAN_ATTACK
                            | native_target_predicate::LINE_OF_SIGHT)
                })
        })
    {
        ai.set_target(world, mob, Some(id));
    }
    let busy = wet
        || s.panic > 0
        || ai.target(mob).is_some()
        || m.is_in_love(mob) == Some(true)
        || feeder_position(world, &s).is_some();
    if s.basking {
        if busy
            || (s.bask_ticks > 1000 && random(100) == 0)
            || (mob.age().is_some_and(|age| age % 20 == 0) && nearby_food(world, mob).is_some())
        {
            s.basking = false;
            s.bask_ticks = 0;
        } else {
            s.bask_ticks += 1;
        }
    } else if !busy && random(15) == 0 && nearby_food(world, mob).is_none() {
        s.basking = true;
    }
    if let Ok(p) = mobs::require_presentation() {
        p.set(
            world,
            mob,
            if s.dig_time > 0 {
                "dig"
            } else if s.basking {
                "bask"
            } else if wet {
                "swim"
            } else {
                ""
            },
            match (s.arctic, s.variant) {
                (true, 0) => "arctic_0",
                (true, _) => "arctic_1",
                (false, 0) => "brown_0",
                _ => "brown_1",
            },
        );
    }
    s.save(mob);
}

pub fn travel(mob: Entity<'_>) -> Option<[f64; 3]> {
    State::load(mob).basking.then_some([0.; 3])
}

fn feeder_position(world: World<'_>, s: &State) -> Option<[f64; 3]> {
    let id = mobs::require().ok()?.by_uuid(world, &s.feeder?)?;
    entities::require()
        .ok()?
        .with_entity(world, id, |e| {
            (e.registry_id() == "minecraft:player" && e.flags() & entities::ENTITY_ALIVE != 0)
                .then(|| e.view().map(|v| v.position))
                .flatten()
        })
        .flatten()
}

fn block_tag(world: World<'_>, p: Pos, tag: &str) -> bool {
    let mut raw = [content::UNLOADED_STATE];
    if !world.read(&[p], &mut raw) || raw[0] == content::UNLOADED_STATE {
        return false;
    }
    content::require()
        .ok()
        .and_then(|c| c.describe_state(raw[0]))
        .is_some_and(|state| {
            tags::require()
                .is_ok_and(|t| t.contains("block", tag, state.split('[').next().unwrap_or(&state)))
        })
}

fn find_dig_site(world: World<'_>, origin: Pos, in_water: bool) -> Option<[i32; 3]> {
    search_dig_site(
        origin,
        in_water,
        |p, y| offset(p, random(15) as i32 - 7, y, random(15) as i32 - 7),
        |p| water(world, p),
        |p| world.block_solid(p) == Some(false),
        |p| block_tag(world, p, "alexsmobs:seal_digables"),
    )
}

fn search_dig_site(
    origin: Pos,
    in_water: bool,
    mut sample: impl FnMut(Pos, i32) -> Pos,
    mut water: impl FnMut(Pos) -> bool,
    mut open: impl FnMut(Pos) -> bool,
    mut diggable: impl FnMut(Pos) -> bool,
) -> Option<[i32; 3]> {
    for _ in 0..15 {
        let parent = if in_water {
            origin
        } else {
            let mut p = sample(origin, 3);
            while p.y > 1 && !water(p) && open(p) {
                p.y -= 1;
            }
            if !water(p) {
                continue;
            }
            p
        };
        for _ in 0..15 {
            let mut p = sample(parent, 0);
            while p.y > 1 && water(p) {
                p.y -= 1;
            }
            if diggable(p) && water(offset(p, 0, 1, 0)) {
                return Some([p.x, p.y, p.z]);
            }
        }
        if in_water {
            break;
        }
    }
    None
}

fn nearby_food(world: World<'_>, mob: Entity<'_>) -> Option<(i32, [f64; 3])> {
    let stacks = stacks::require().ok()?;
    items::nearest(world, mob, 16., |e| {
        e.view()
            .is_some_and(|v| v.kind & entities::ENTITY_ITEM != 0)
            && stacks
                .entity_stack(e)
                .and_then(|b| items::item(&b))
                .is_some_and(|id| food(&id))
    })
}

fn eat(world: World<'_>, mob: Entity<'_>, s: &mut State, id: i32) -> bool {
    let (Ok(es), Ok(stacks), Ok(m), Some(v)) = (
        entities::require(),
        stacks::require(),
        mobs::require(),
        mob.view(),
    ) else {
        return false;
    };
    let eaten = es
        .with_entity(world, id, |e| {
            let b = stacks.entity_stack(e)?;
            let item = items::item(&b)?;
            if !food(&item) {
                return None;
            }
            let thrower = stacks.thrower(e);
            stacks.take_one(e, &b)?;
            Some((item, thrower))
        })
        .flatten();
    let Some((item, thrower)) = eaten else {
        return false;
    };
    if items::tagged(OFFERINGS, &item) {
        s.fish_feedings = s.fish_feedings.saturating_add(1);
        if s.fish_feedings >= 3 {
            if let Some(owner) = thrower {
                s.feeder = Some(owner);
            }
            s.fish_feedings = 0;
        }
        if let Ok(f) = effects::require() {
            f.play_sound(world, v.position, "minecraft:entity.cat.eat", 6, 1., 1.);
            f.emit_game_event(world, "minecraft:eat", v.position, Some(mob.id()));
        }
    } else {
        s.feeder = None;
    }
    m.heal(mob, 10.);
    s.save(mob);
    true
}

// The native explicit roll uses a carrier entity; this table has no entity-dependent
// conditions. The loader does not support set_potion, so restore the water component
// on the plain potion produced by the release's dedicated water-bottle entry.
fn reward(world: World<'_>, at: Pos) -> Vec<Vec<u8>> {
    let Some(rolled) = container_loot::require().ok().and_then(|loot| {
        loot.roll_entity(
            world,
            at,
            "alexsmobs:gameplay/seal_reward",
            "minecraft:frog",
            "minecraft:generic",
            random(i64::MAX as u64) as i64,
        )
    }) else {
        return Vec::new();
    };
    rolled
        .into_iter()
        .map(|bytes| {
            if items::item(&bytes).as_deref() != Some("minecraft:potion") {
                return bytes;
            }
            use fastnbt::Value;
            let Ok(mut nbt) = fastnbt::from_bytes::<super::MobNbt>(&bytes) else {
                return bytes;
            };
            let components = nbt
                .entry("components".into())
                .or_insert_with(|| Value::Compound(super::MobNbt::new()));
            if let Value::Compound(c) = components {
                c.entry("minecraft:potion_contents".into())
                    .or_insert_with(|| {
                        Value::Compound(super::MobNbt::from([(
                            "potion".into(),
                            Value::String("minecraft:water".into()),
                        )]))
                    });
            }
            fastnbt::to_bytes(&nbt).unwrap_or(bytes)
        })
        .collect()
}

// SealAIDiveForItems.java:99-108: carry the first stack and drop the rest at the dig site.
fn collect_dig_reward(
    mut rolled: Vec<Vec<u8>>,
    mut drop_extra: impl FnMut(&[u8]) -> bool,
) -> Vec<Vec<u8>> {
    if rolled.len() > 1 {
        let mut extras = rolled.split_off(1);
        // Keep failed spawns for delivery rather than silently losing loot.
        extras.retain(|stack| !drop_extra(stack));
        rolled.extend(extras);
    }
    rolled
}

fn release_reward(world: World<'_>, at: [f64; 3], to: Option<[f64; 3]>, s: &mut State) {
    let Ok(stacks) = stacks::require() else {
        return;
    };
    let motion = to.map_or([0.; 3], |to| {
        let delta = [to[0] - at[0], to[1] + 1. - at[1], to[2] - at[2]];
        let length = delta.iter().map(|x| x * x).sum::<f64>().sqrt().max(0.01);
        [
            delta[0] / length * 0.5,
            0.1 + delta[1] / length * 0.2,
            delta[2] / length * 0.5,
        ]
    });
    s.reward
        .retain(|b| stacks.spawn(world, at, motion, b).is_none());
}

fn dig_center(floor: Pos) -> [f64; 3] {
    [
        f64::from(floor.x) + 0.5,
        f64::from(floor.y) + 1.5,
        f64::from(floor.z) + 0.5,
    ]
}

fn dive(phase: u32, world: World<'_>, mob: Entity<'_>, s: &mut State) -> bool {
    let (Ok(ai), Some(v)) = (mob_ai::require(), mob.view()) else {
        return false;
    };
    if phase == goal_phase::STOP {
        release_reward(world, v.position, None, s);
        s.dig_site = None;
        s.dig_time = 0;
        s.fish_feedings = 0;
        s.save(mob);
        ai.stop(mob);
        return false;
    }
    let Some(player) = feeder_position(world, s) else {
        return false;
    };
    if s.panic > 0 || ai.target(mob).is_some() {
        return false;
    }
    if phase == goal_phase::CAN_START {
        s.dig_site = find_dig_site(world, pos(v.position), wet(world, mob));
        s.save(mob);
    }
    let Some([x, y, z]) = s.dig_site else {
        return false;
    };
    let floor = Pos { x, y, z };
    if !water(world, offset(floor, 0, 1, 0)) {
        return false;
    }
    if phase == goal_phase::TICK {
        s.basking = false;
        if !s.reward.is_empty() {
            ai.walk_to(mob, player, 1.);
            if items::distance(v.position, player) < 2. {
                release_reward(world, v.position, Some(player), s);
                if s.reward.is_empty() {
                    s.feeder = None;
                    s.dig_site = None;
                    ai.stop(mob);
                }
            }
        } else {
            let at = dig_center(floor);
            if items::distance(v.position, at) < 2_f64.sqrt() {
                ai.stop(mob);
                s.dig_time += 1;
                if s.dig_time.is_multiple_of(5)
                    && let Ok(f) = effects::require()
                {
                    f.play_sound(
                        world,
                        v.position,
                        "minecraft:block.sand.hit",
                        6,
                        1.,
                        0.5 + random(501) as f32 / 1000.,
                    );
                }
                if s.dig_time >= 100 {
                    s.reward = collect_dig_reward(reward(world, floor), |stack| {
                        stacks::require().is_ok_and(|stacks| {
                            stacks.spawn(world, v.position, [0.; 3], stack).is_some()
                        })
                    });
                    s.dig_time = 0;
                }
            } else {
                ai.walk_to(mob, at, 1.);
                ai.look_at(mob, center(floor));
            }
        }
        s.save(mob);
    }
    true
}

fn destination(world: World<'_>, origin: Pos, want_water: bool) -> Option<[f64; 3]> {
    for _ in 0..15 {
        let mut p = offset(origin, random(65) as i32 - 32, 4, random(65) as i32 - 32);
        for _ in 0..16 {
            if water(world, p)
                || world.block_solid(p) != Some(false)
                || world.block_solid(offset(p, 0, -1, 0)) == Some(true)
            {
                break;
            }
            p.y -= 1;
        }
        if (want_water && water(world, p))
            || (!want_water
                && !water(world, p)
                && world.block_solid(p) == Some(false)
                && world.block_solid(offset(p, 0, -1, 0)) == Some(true))
        {
            return Some(center(p));
        }
    }
    None
}
fn flee(at: [f64; 3], threat: Option<[f64; 3]>) -> [f64; 3] {
    let angle = threat.map_or_else(
        || random(360) as f64 * std::f64::consts::PI / 180.,
        |p| (at[2] - p[2]).atan2(at[0] - p[0]),
    );
    [at[0] + 12. * angle.cos(), at[1], at[2] + 12. * angle.sin()]
}
pub fn owns(key: u64) -> bool {
    matches!(key, BASK | WATER | PANIC | AVOID | TEMPT | DIVE | PICKUP)
}
pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(m), Ok(ai), Some(v)) = (mobs::require(), mob_ai::require(), mob.view()) else {
        return false;
    };
    let mut s = State::load(mob);
    if key == DIVE {
        return dive(phase, world, mob, &mut s);
    }
    if phase == goal_phase::STOP {
        if key == BASK {
            s.basking = false;
            s.bask_ticks = 0;
        }
        if key == WATER {
            s.destination = None;
        }
        if key == TEMPT {
            s.tempt_delay = 100;
        }
        s.save(mob);
        ai.stop(mob);
        return false;
    }
    let moving = matches!(phase, goal_phase::START | goal_phase::TICK);
    match key {
        BASK => {
            if moving {
                ai.stop(mob);
            }
            s.basking
        }
        PICKUP => {
            if s.panic > 0 || feeder_position(world, &s).is_some() {
                return false;
            }
            let Some((id, at)) = nearby_food(world, mob) else {
                return false;
            };
            if moving {
                if items::distance(v.position, at) < 1.5 {
                    eat(world, mob, &mut s, id);
                    ai.stop(mob);
                } else {
                    ai.walk_to(mob, at, 1.);
                }
            }
            true
        }
        WATER => {
            let wet = wet(world, mob);
            let land_target = ai.target(mob).is_some_and(|id| {
                entities::require().is_ok_and(|e| {
                    e.with_entity(world, id, |target| !self::wet(world, target))
                        .unwrap_or(false)
                })
            });
            let leave = m.passengers(mob).is_empty() && (s.swim > 600 || land_target);
            if (wet && !leave) || (!wet && (leave || s.swim > -1000)) {
                return false;
            }
            if phase == goal_phase::CAN_START {
                s.destination = destination(world, pos(v.position), !wet);
                s.save(mob);
            }
            let Some(at) = s.destination else {
                return false;
            };
            if phase == goal_phase::CONTINUE
                && (!ai.navigating(mob) || items::distance(v.position, at) < 0.8)
            {
                return false;
            }
            if moving {
                ai.walk_to(mob, at, 1.);
            }
            true
        }
        PANIC => {
            if s.panic == 0 {
                return false;
            }
            if moving && !ai.navigating(mob) {
                ai.walk_to(mob, flee(v.position, s.threat), 1.6);
            }
            true
        }
        AVOID => {
            let Some((_, at)) = items::nearest(world, mob, 20., |e| {
                m.kind(e) == Some("alexsmobs:orca") && e.flags() & entities::ENTITY_ALIVE != 0
            }) else {
                return false;
            };
            if moving && !ai.navigating(mob) {
                ai.walk_to(
                    mob,
                    flee(v.position, Some(at)),
                    if items::distance(v.position, at) < 7. {
                        1.
                    } else {
                        1.3
                    },
                );
            }
            true
        }
        TEMPT => {
            if s.tempt_delay > 0 {
                return false;
            }
            let Some((_, at)) = items::nearest(world, mob, 10., |e| {
                e.registry_id() == "minecraft:player"
                    && [
                        e.player_selected_slot()
                            .and_then(|i| e.player_inventory_item(i)),
                        e.player_inventory_item(40),
                    ]
                    .into_iter()
                    .flatten()
                    .any(|id| food(&id))
            }) else {
                return false;
            };
            if moving {
                ai.look_at(mob, at);
                if items::distance(v.position, at) > 2.5 {
                    ai.walk_to(mob, at, 1.1);
                } else {
                    ai.stop(mob);
                }
            }
            true
        }
        _ => false,
    }
}

fn floor_allowed(biome: &str, block: &str, tagged: bool) -> bool {
    if matches!(
        biome,
        "minecraft:frozen_ocean" | "minecraft:deep_frozen_ocean"
    ) {
        block == "minecraft:ice"
    } else {
        tagged
    }
}

pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    let floor = Pos {
        y: check.position.y - 1,
        ..check.position
    };
    let (Ok(c), Ok(t)) = (content::require(), tags::require()) else {
        return false;
    };
    let mut raw = [content::UNLOADED_STATE];
    if !world.read(&[floor], &mut raw) || raw[0] == content::UNLOADED_STATE {
        return false;
    }
    let Some(state) = c.describe_state(raw[0]) else {
        return false;
    };
    let block = state.split('[').next().unwrap_or(&state);
    floor_allowed(
        check.biome,
        block,
        t.contains("block", "alexsmobs:seal_spawns", block),
    ) && world
        .raw_brightness(check.position, 0)
        .is_some_and(|light| light > 8)
}

fn death(world: World<'_>, mob: Entity<'_>) {
    if let Some(v) = mob.view() {
        let mut s = State::load(mob);
        release_reward(world, v.position, None, &mut s);
        s.save(mob);
    }
    if let Ok(l) = mobs::require_loot() {
        l.select_default(mob, "alexsmobs:entities/seal");
    }
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    let m = mobs::require()?;
    for ext in [
        MobsExtension::Taming,
        MobsExtension::LogicalBreeding,
        MobsExtension::SuccessfulSpawns,
        MobsExtension::OffspringInitialization,
    ] {
        m.require_extension(ext)?;
    }
    mobs::require_lifecycle()?;
    mobs::require_presentation()?;
    mob_ai::require_goal_control()?;
    let c = content::require()?;
    for ext in [
        WorldExtension::FluidId,
        WorldExtension::BlockSolid,
        WorldExtension::DescribeState,
        WorldExtension::RawBrightness,
        WorldExtension::Surface,
    ] {
        c.require_extension(ext)?;
    }
    let e = entities::require()?;
    for ext in [
        entities::EntitiesExtension::PlayerInventory,
        entities::EntitiesExtension::WaterContact,
        entities::EntitiesExtension::MobGeometry,
        entities::EntitiesExtension::Carriers,
    ] {
        e.require_extension(ext)?;
    }
    mobs::require_loot()?.require_select_default()?;
    effects::require()?.require_mob_sounds()?;
    effects::require()?.require_game_events()?;
    stacks::require()?.require_pickup()?;
    container_loot::require()?.require_explicit_rolls()?;
    tags::require()?;
    Ok(())
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let m = mobs::require().map_err(missing)?;
    m.add_mob(
        reg,
        &Mob {
            id: KIND,
            carrier: "minecraft:frog",
            attributes: &[
                ("minecraft:max_health", 10.),
                ("minecraft:attack_damage", 2.),
                ("minecraft:movement_speed", 0.18_f32 as f64),
                ("minecraft:follow_range", 16.),
                ("minecraft:armor", 0.),
            ],
        },
    )?;
    entities::require()
        .map_err(missing)?
        .mob_geometry(reg, KIND, [1.45, 0.9, 0.765], false, "")?;
    m.add_spawn(reg, &Spawn {
        kind: KIND,
        biomes: "#minecraft:is_beach|#minecraft:is_overworld&#minecraft:is_ocean&#forge:is_cold/overworld|minecraft:cold_ocean|minecraft:deep_cold_ocean|minecraft:frozen_ocean|minecraft:deep_frozen_ocean|terralith:gravel_beach|biomesoplenty:dune_beach|minecraft:stony_shore",
        category: SpawnCategory::Creature,
        weight: 20,
        min_count: 3,
        max_count: 8,
        location: SpawnLocation::Unrestricted,
        carrier_rules: false,
    }, super::spawn_rule)?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, KIND)?;
    for (key, priority, controls) in [
        (BASK, 0, goal_control::MOVE | goal_control::JUMP),
        (WATER, 3, goal_control::MOVE),
        (PANIC, 4, goal_control::MOVE),
        (DIVE, 6, goal_control::MOVE | goal_control::LOOK),
        (PICKUP, 6, goal_control::MOVE),
        (AVOID, 9, goal_control::MOVE),
        (TEMPT, 10, goal_control::MOVE | goal_control::LOOK),
    ] {
        ai.add_goal(
            reg,
            &Goal {
                kind: KIND,
                key,
                priority,
                controls,
            },
        )?;
    }
    m.add_breeding_goal(reg, KIND, 2, 1.)?;
    m.on_spawned(reg, KIND, spawned)?;
    m.on_bred(reg, KIND, bred)?;
    interaction::require()
        .map_err(missing)?
        .on_use_mob(reg, KIND, super::pack2::use_mob)?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        KIND,
        0,
        Some(super::pack5::lifecycle_tick),
        Some(super::pack5::lifecycle_travel),
    )?;
    m.on_death(reg, KIND, death)?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "alexsmobs:seal_idle",
        "alexsmobs:seal_hurt",
        "alexsmobs:seal_hurt",
        "",
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diving_measures_reach_from_the_center_of_the_water_block() {
        let floor = Pos { x: -2, y: 5, z: 3 };
        let at = dig_center(floor);
        assert_eq!(at, [-1.5, 6.5, 3.5]);
        assert!(items::distance([-1.5, 7.8, 3.5], at) < 2_f64.sqrt());
        assert!(items::distance([-1.5, 5., 3.5], at) >= 2_f64.sqrt());
    }

    #[test]
    fn seal_carries_first_dig_reward_and_drops_additional_stacks() {
        let mut dropped = Vec::new();
        let carried = collect_dig_reward(vec![vec![1], vec![2], vec![3]], |stack| {
            dropped.push(stack.to_vec());
            true
        });
        assert_eq!(carried, vec![vec![1]]);
        assert_eq!(dropped, vec![vec![2], vec![3]]);

        let carried = collect_dig_reward(vec![vec![1], vec![2]], |_| false);
        assert_eq!(carried, vec![vec![1], vec![2]]);
        assert!(collect_dig_reward(Vec::new(), |_| panic!("no loot to drop")).is_empty());
    }

    #[test]
    fn land_dig_search_samples_seafloor_around_discovered_water() {
        let origin = Pos { x: 0, y: 5, z: 0 };
        let mut samples = 0;
        let result = search_dig_site(
            origin,
            false,
            |p, y| {
                samples += 1;
                offset(p, 1, y, 0)
            },
            |p| (1..=2).contains(&p.x) && (2..=4).contains(&p.y),
            |p| p.y > 4,
            |p| p.x == 2 && p.y == 1,
        );
        assert_eq!(result, Some([2, 1, 0]));
        assert_eq!(samples, 2);
    }

    #[test]
    fn underwater_dig_search_only_samples_fifteen_columns() {
        let origin = Pos { x: 0, y: 5, z: 0 };
        let mut samples = 0;
        let result = search_dig_site(
            origin,
            true,
            |p, y| {
                samples += 1;
                assert_eq!(y, 0);
                p
            },
            |p| p.y > 1,
            |_| panic!("underwater search must not descend through air"),
            |_| false,
        );
        assert_eq!(result, None);
        assert_eq!(samples, 15);
    }

    #[test]
    fn frozen_ocean_requires_regular_ice_even_when_other_floor_is_tagged() {
        for biome in ["minecraft:frozen_ocean", "minecraft:deep_frozen_ocean"] {
            assert!(floor_allowed(biome, "minecraft:ice", false));
            assert!(!floor_allowed(biome, "minecraft:packed_ice", true));
        }
        assert!(floor_allowed("minecraft:beach", "minecraft:sand", true));
        assert!(!floor_allowed("minecraft:beach", "minecraft:ice", false));
    }
}
