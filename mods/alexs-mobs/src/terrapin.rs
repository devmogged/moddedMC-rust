//! Alex's Mobs 1.22.9: terrapin.
use super::random;
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, Block, BlockMaterial, NativeBlockDrop, NativeBlockLootResult, World},
    effects,
    entities::{self, Entity},
    interaction::{
        self, BlockItemPlaced, BlockUseResult, InteractionExtension, UseBlock, UseMob, UseOnBlock,
        UseResult,
    },
    items::{self, Item},
    mob_ai::{self, Goal, goal_control, goal_phase, native_goal_kind},
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    tags,
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:terrapin";
pub const BUCKET: &str = "alexsmobs:terrapin_bucket";
pub const EGG: &str = "alexsmobs:terrapin_egg";
const BREED: &str = "alexsmobs:terrapin_breedables";
const EGG_PARENTS: &str = "alexsmobs:terrapin_parents";
pub const WATER: u64 = 0x5445_0001;
pub const TEMPT: u64 = 0x5445_0002;
pub const WANDER: u64 = 0x5445_0003;
pub const MATE: u64 = 0x5445_0004;
pub const LAY_EGG: u64 = 0x5445_0005;
pub const LAND_WANDER: u64 = 0x5445_0006;
pub const BREATHE: u64 = 0x5445_0007;
const COLORS: [i32; 6] = [0xab4935, 0xc2a629, 0x363533, 0xebe9e1, 0x60a372, 0xc29b72];
const VARIANTS: [&str; 7] = [
    "green",
    "black",
    "brown",
    "koopa",
    "painted",
    "red_eared",
    "overlay",
];
const WEIGHTS: [u64; 7] = [800, 1100, 1000, 5, 800, 1300, 900];

fn variant(mut roll: u64) -> usize {
    for (i, weight) in WEIGHTS.into_iter().enumerate() {
        if roll < weight {
            return i;
        }
        roll -= weight;
    }
    VARIANTS.len() - 1
}

#[derive(Clone, Copy, Serialize, Deserialize)]
struct Genes {
    variant: i32,
    shell: i32,
    skin: i32,
    colors: [i32; 3],
}

impl Genes {
    fn read(state: &State) -> Self {
        Self {
            variant: state.variant as i32,
            shell: state.shell as i32,
            skin: state.skin as i32,
            colors: state.colors,
        }
    }

    fn inherit(self, other: Self, state: &mut State) {
        let choose = |first, second| if random(2) == 0 { first } else { second };
        state.variant = choose(self.variant, other.variant).clamp(0, 6) as usize;
        state.shell = choose(self.shell, other.shell).clamp(0, 6) as u64;
        state.skin = choose(self.skin, other.skin).clamp(0, 3) as u64;
        state.colors = std::array::from_fn(|i| {
            (self.colors[i].clamp(0, 0xffffff) + other.colors[i].clamp(0, 0xffffff)) / 2
        });
        if random(100) < 15 {
            state.variant = VARIANTS.len() - 1;
            state.colors[random(2) as usize] = random(0xffffff) as i32;
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Parents {
    first: Genes,
    second: Genes,
}

fn carried_parents(item: &super::MobNbt) -> Option<Parents> {
    let Value::Compound(components) = item.get("components")? else {
        return None;
    };
    let Value::Compound(data) = components.get("minecraft:custom_data")? else {
        return None;
    };
    let parent_data = data.get(EGG_PARENTS)?;
    fastnbt::from_value(parent_data).ok()
}

fn egg_loot(drop: NativeBlockDrop<'_>) -> NativeBlockLootResult {
    let Some(description) = content::require()
        .ok()
        .and_then(|content| content.describe_state(drop.state))
    else {
        return NativeBlockLootResult::Keep;
    };
    if egg_props(&description).is_none() {
        return NativeBlockLootResult::Keep;
    }
    let Some(nbt) = drop.block_entity else {
        return NativeBlockLootResult::Discard;
    };
    let Ok(parents) = fastnbt::from_bytes::<Parents>(nbt) else {
        return NativeBlockLootResult::Keep;
    };
    let Ok(mut item) = fastnbt::from_bytes::<super::MobNbt>(drop.stack) else {
        return NativeBlockLootResult::Keep;
    };
    let Value::Compound(components) = item
        .entry("components".into())
        .or_insert_with(|| Value::Compound(Default::default()))
    else {
        return NativeBlockLootResult::Keep;
    };
    let Value::Compound(data) = components
        .entry("minecraft:custom_data".into())
        .or_insert_with(|| Value::Compound(Default::default()))
    else {
        return NativeBlockLootResult::Keep;
    };
    let Ok(saved) = fastnbt::to_value(&parents) else {
        return NativeBlockLootResult::Keep;
    };
    data.insert(EGG_PARENTS.into(), saved);
    match fastnbt::to_bytes(&item) {
        Ok(item) => NativeBlockLootResult::Replace(item),
        Err(_) => NativeBlockLootResult::Keep,
    }
}

fn egg_placed(placed: &mut BlockItemPlaced<'_>) {
    if !content::require()
        .ok()
        .and_then(|content| content.describe_state(placed.state))
        .is_some_and(|state| egg_props(&state).is_some())
    {
        return;
    }
    let Some(parents) = fastnbt::from_bytes::<super::MobNbt>(placed.original)
        .ok()
        .and_then(|stack| carried_parents(&stack))
    else {
        return;
    };
    if let Some(snapshot) = placed.world.entity_snapshot(placed.position)
        && snapshot.state == placed.state
    {
        super::compare_block_entity_fields(placed.world, placed.position, &snapshot, &parents);
    }
}

pub(super) fn stack_eggs(click: &mut UseBlock<'_>, description: &str) -> Option<BlockUseResult> {
    let (count, hatch) = egg_props(description)?;
    if count == 4 || !click.with_item {
        return None;
    }
    let held = click.stack.read()?;
    let mut item: super::MobNbt = fastnbt::from_bytes(&held).ok()?;
    if !matches!(item.get("id"), Some(Value::String(id)) if id == EGG) {
        return None;
    }
    Some(
        if add_egg(click, count, hatch, &held, &mut item).is_some() {
            BlockUseResult::Success
        } else {
            BlockUseResult::Fail
        },
    )
}

fn add_egg(
    click: &mut UseBlock<'_>,
    count: u32,
    hatch: u32,
    held: &[u8],
    item: &mut super::MobNbt,
) -> Option<()> {
    let snapshot = click.world.entity_snapshot(click.position)?;
    if snapshot.state != click.state {
        return None;
    }
    let updated = if let Some(parents) = carried_parents(item) {
        super::block_entity_with_fields(&snapshot, &parents)?
    } else {
        snapshot.nbt.clone()
    };
    let state = content::require()
        .ok()?
        .state(&format!("{EGG}[eggs={},hatch={hatch}]", count + 1))?;
    let committed = if click.creative {
        click
            .world
            .compare_replace_entity(click.position, &snapshot, state, Some(&updated))
    } else {
        let held_count = click.stack.count();
        let remainder = if held_count > 1 {
            item.insert(
                "count".into(),
                Value::Int(i32::try_from(held_count).ok()? - 1),
            );
            fastnbt::to_bytes(item).ok()?
        } else if held_count == 1 {
            Vec::new()
        } else {
            return None;
        };
        click.compare_hand_block_state(held, &remainder, &snapshot, state, &updated)
    };
    if !committed {
        return None;
    }
    let at = center(click.position);
    click
        .world
        .emit_game_event("minecraft:block_place", at, click.player.map(Entity::id));
    sound(click.world, at, "minecraft:block.metal.place", 1., 0.8);
    Some(())
}

#[derive(Clone, Serialize, Deserialize)]
struct State {
    variant: usize,
    shell: u64,
    skin: u64,
    colors: [i32; 3],
    swim: i32,
    hide: u32,
    roll: i32,
    limit: i32,
    yaw: f32,
    delta: [f64; 2],
    bounce: u32,
    launcher: Option<i32>,
    egg: bool,
    #[serde(default)]
    partner: Option<Genes>,
    from_bucket: bool,
    courtship: u32,
    destination: Option<[f64; 3]>,
    #[serde(default)]
    swim_progress: u8,
    #[serde(default)]
    lay_destination: Option<[f64; 3]>,
    #[serde(default)]
    wander_destination: Option<[f64; 3]>,
    #[serde(default)]
    land_destination: Option<[f64; 3]>,
    #[serde(default)]
    tempt_cooldown: u8,
}
impl Default for State {
    fn default() -> Self {
        Self {
            variant: variant(random(WEIGHTS.iter().sum())),
            shell: random(7),
            skin: random(4),
            colors: std::array::from_fn(|_| COLORS[random(6) as usize]),
            swim: -1000,
            hide: 0,
            roll: 0,
            limit: 0,
            yaw: 0.,
            delta: [0.; 2],
            bounce: 0,
            launcher: None,
            egg: false,
            partner: None,
            from_bucket: false,
            courtship: 0,
            destination: None,
            swim_progress: 0,
            lay_destination: None,
            wander_destination: None,
            land_destination: None,
            tempt_cooldown: 0,
        }
    }
}
impl State {
    fn load(m: mobs::Mobs, e: Entity<'_>) -> Self {
        m.state(e)
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }
    fn save(&self, m: mobs::Mobs, e: Entity<'_>) {
        if let Ok(b) = serde_json::to_vec(self) {
            m.set_state(e, &b);
        }
    }
    fn swim_tick(&mut self, wet: bool) {
        self.swim = if wet {
            self.swim.saturating_add(1).max(0)
        } else {
            self.swim.saturating_sub(1).min(0)
        };
    }
    fn step_height(&mut self, wet: bool) -> f64 {
        self.swim_progress = if wet {
            (self.swim_progress + 1).min(5)
        } else {
            self.swim_progress.saturating_sub(1)
        };
        if self.swim_progress > 0 { 1. } else { 0.6 }
    }
    fn enter(&self) -> bool {
        !self.egg && self.swim <= -1000
    }
    fn leave(&self) -> bool {
        self.egg || self.swim > 600
    }
    fn stopped(&self) -> bool {
        self.hide > 0 || self.limit > 0 || self.roll > 0
    }
    fn destination(&mut self, key: u64) -> &mut Option<[f64; 3]> {
        match key {
            WANDER => &mut self.wander_destination,
            LAND_WANDER => &mut self.land_destination,
            _ => &mut self.destination,
        }
    }
    fn stomp(&mut self, player: i32, yaw: f32, duration: u64, retreated: bool) {
        if !retreated {
            self.hide += 40 + duration as u32 % 40;
        } else if self.limit == 0 && self.roll == 0 {
            self.limit = 100 + duration as i32 % 100;
            self.hide = self.limit as u32;
            self.yaw = yaw;
            self.launcher = Some(player);
        }
    }
    fn spin_tick(&mut self, end_delay: u64) -> bool {
        self.roll += 1;
        if self.roll > self.limit {
            self.roll = 0;
            self.limit = 0;
            self.hide = 10 + end_delay as u32 % 30;
            self.launcher = None;
            return false;
        }
        true
    }
    fn collision(&mut self, x_axis: bool, jitter: i32) {
        if self.bounce == 0 {
            self.bounce = 10;
            self.yaw = (if x_axis {
                self.yaw - 180.
            } else {
                180. - self.yaw
            }) + jitter as f32;
        } else {
            self.limit -= 30;
        }
    }
}
fn spin_delta(yaw: f32, baby: bool, motion: [f64; 2]) -> [f64; 2] {
    let angle = f64::from(yaw).to_radians();
    let speed = if baby { 0.3 } else { 0.5 };
    [
        motion[0] - angle.sin() * speed,
        motion[1] + angle.cos() * speed,
    ]
}
fn spin_damage(roll: u64) -> f32 {
    4. + roll as f32 / 1000.
}
fn pos(v: [f64; 3]) -> Pos {
    Pos {
        x: v[0].floor() as i32,
        y: v[1].floor() as i32,
        z: v[2].floor() as i32,
    }
}
fn center(p: Pos) -> [f64; 3] {
    [p.x as f64 + 0.5, p.y as f64, p.z as f64 + 0.5]
}
fn dist(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum()
}
fn water(world: World<'_>, p: Pos) -> bool {
    matches!(
        world.fluid_id(p).as_deref(),
        Some("minecraft:water" | "minecraft:flowing_water")
    )
}
fn wet(world: World<'_>, e: Entity<'_>, at: Pos) -> bool {
    e.water_contact().map_or_else(|| water(world, at), |v| v.0)
}
fn block(world: World<'_>, p: Pos) -> Option<String> {
    let mut state = [0];
    world.read(&[p], &mut state).then_some(())?;
    content::require().ok()?.describe_state(state[0])
}
fn air(world: World<'_>, p: Pos) -> bool {
    matches!(
        block(world, p).as_deref(),
        Some("minecraft:air" | "minecraft:cave_air" | "minecraft:void_air")
    )
}
fn tagged(registry: &str, tag: &str, id: &str) -> bool {
    tags::require().is_ok_and(|t| t.contains(registry, tag, id))
}
fn habitat(world: World<'_>, p: Pos) -> bool {
    block(world, Pos { y: p.y - 1, ..p }).is_some_and(|b| {
        let id = b.split('[').next().unwrap_or(&b);
        tagged("block", "minecraft:sand", id) || tagged("block", "alexsmobs:crocodile_spawns", id)
    })
}
fn seek(p: Pos, radius: i32, vertical: i32, predicate: impl Fn(Pos) -> bool) -> Option<Pos> {
    for _ in 0..15 {
        let x = p.x + random((radius * 2 + 1) as u64) as i32 - radius;
        let z = p.z + random((radius * 2 + 1) as u64) as i32 - radius;
        for y in (p.y - vertical..=p.y + vertical).rev() {
            let q = Pos { x, y, z };
            if predicate(q) {
                return Some(q);
            }
        }
    }
    None
}
fn nearest(
    world: World<'_>,
    e: Entity<'_>,
    r: f64,
    pred: impl Fn(Entity<'_>) -> bool,
) -> Option<(i32, [f64; 3])> {
    let es = entities::require().ok()?;
    let at = e.view()?.position;
    es.entities_in(world, at.map(|x| x - r), at.map(|x| x + r), e.id())
        .into_iter()
        .filter_map(|id| {
            es.with_entity(world, id, |other| {
                let p = other.view()?.position;
                (dist(at, p) <= r * r && pred(other)).then_some((id, p))
            })
            .flatten()
        })
        .min_by(|a, b| dist(at, a.1).total_cmp(&dist(at, b.1)))
}
fn sound(world: World<'_>, at: [f64; 3], id: &str, volume: f32, pitch: f32) {
    if let Ok(fx) = effects::require() {
        fx.play_sound(world, at, id, 5, volume, pitch);
    }
}
fn write(world: World<'_>, p: Pos, state: u32) -> bool {
    world.write(&[abi::BlockUpdate {
        position: p,
        state,
        flags: abi::UPDATE_ALL,
    }]) == 1
}

pub(super) fn tick(world: World<'_>, e: Entity<'_>) {
    let (Ok(m), Ok(ai), Ok(es), Some(v), Some(body)) = (
        mobs::require(),
        mob_ai::require(),
        entities::require(),
        e.view(),
        e.body(),
    ) else {
        return;
    };
    let mut s = State::load(m, e);
    let p = pos(v.position);
    let wet = wet(world, e, p);
    let baby = m.age(e).is_some_and(|a| a < 0);
    if e.age() == Some(1) {
        e.set_air_supply(4800);
        if let Ok(g) = mob_ai::require_goal_control() {
            g.add(e, native_goal_kind::ESCAPE_DANGER, 6, 1.1, "");
            g.add(e, native_goal_kind::LOOK_AROUND, 8, 1., "");
            g.add(
                e,
                native_goal_kind::LOOK_AT_ENTITY,
                8,
                6.,
                "minecraft:player",
            );
        }
    }
    if !e.water_contact().is_some_and(|v| v.1) {
        e.set_air_supply(4800);
    }
    s.swim_tick(wet);
    s.tempt_cooldown = s.tempt_cooldown.saturating_sub(1);
    e.set_step_height(s.step_height(wet));
    if s.limit != 0 || s.roll != 0 {
        ai.stop(e);
        if s.spin_tick(random(30)) {
            if s.roll == 1 {
                s.delta = spin_delta(s.yaw, baby, [v.motion[0], v.motion[2]]);
            } else if m.movement_collided(e) == Some(true) {
                // shortcut: the collision flag has no contact normal. Probe along X
                // to distinguish the two horizontal reflection axes.
                let x = [
                    v.position[0] + s.delta[0],
                    v.position[1] + 0.2,
                    v.position[2],
                ];
                let x_axis = world
                    .raycast(v.position, x, Some(e.id()))
                    .is_some_and(|(b, _)| b.is_some());
                let reflect = s.bounce == 0;
                s.collision(x_axis, random(40) as i32 - 20);
                if reflect {
                    s.delta = spin_delta(s.yaw, baby, [0.; 2]);
                }
            }
            s.bounce = s.bounce.saturating_sub(1);
            e.change(&abi::EntityChange {
                mask: abi::SET_MOTION | abi::SET_YAW | abi::SET_HEAD_YAW | abi::SET_BODY_YAW,
                motion: [
                    s.delta[0],
                    if s.roll == 1 { 0. } else { v.motion[1] },
                    s.delta[1],
                ],
                yaw: s.yaw,
                head_yaw: s.yaw,
                body_yaw: s.yaw,
                ..Default::default()
            });
            if s.roll > 5 && !baby {
                for id in es.entities_in(
                    world,
                    body.min.map(|x| x - 0.3),
                    body.max.map(|x| x + 0.3),
                    e.id(),
                ) {
                    es.with_entity(world, id, |other| {
                        if m.kind(other) != Some(KIND)
                            && !m.allied(e, other)
                            && other.view().is_some_and(|v| {
                                v.kind & (entities::ENTITY_LIVING | entities::ENTITY_PLAYER) != 0
                            })
                        {
                            let damage = spin_damage(random(4000));
                            // Attribution uses the launching player while they remain loaded.
                            if let Some(launcher) = s.launcher
                                && es
                                    .with_entity(world, launcher, |p| {
                                        p.registry_id() == "minecraft:player"
                                    })
                                    .unwrap_or(false)
                            {
                                other.hurt_by(launcher, "minecraft:mob_attack", damage);
                            } else {
                                ai.attack(world, e, id, damage);
                            }
                        }
                    });
                }
            }
        }
    }
    if !wet {
        // The synchronized retreat flag is updated only after processing all players.
        let retreated = s.hide > 0 && s.limit == 0 && s.roll == 0;
        let mut max = body.max;
        max[1] += 0.15;
        let mut min = body.min;
        min[1] -= 0.15;
        for id in es.entities_in(world, min, max, e.id()) {
            if let Some(yaw) = es
                .with_entity(world, id, |other| {
                    let o = other.view()?;
                    (other.registry_id() == "minecraft:player"
                        && !o.on_ground
                        && o.position[1] > v.position[1] + e.eye_height().unwrap_or(0.38))
                    .then_some(o.head_yaw)
                })
                .flatten()
            {
                s.stomp(id, yaw, random(100), retreated);
            }
        }
    }
    s.hide = s.hide.saturating_sub(1);
    if s.hide > 0 && s.limit == 0 && s.roll == 0 {
        ai.stop(e);
        e.change(&abi::EntityChange {
            mask: abi::SET_MOTION,
            motion: [0., v.motion[1], 0.],
            ..Default::default()
        });
    }
    if let Ok(p) = mobs::require_presentation() {
        p.set(
            world,
            e,
            if s.limit != 0 || s.roll != 0 {
                "spin"
            } else if s.hide > 0 {
                "retreat"
            } else {
                ""
            },
            if e.display_name()
                .is_some_and(|name| name.to_lowercase().contains("koopa"))
            {
                "koopa"
            } else {
                VARIANTS[s.variant.min(VARIANTS.len() - 1)]
            },
        );
    }
    // shortcut: the carrier keeps its native swimming navigation and travel; the
    // release switches between separate land and semi-aquatic move controllers.
    s.save(m, e);
}

pub fn owns(key: u64) -> bool {
    matches!(
        key,
        WATER | TEMPT | WANDER | MATE | LAY_EGG | LAND_WANDER | BREATHE
    )
}
pub fn goal(phase: u32, key: u64, world: World<'_>, e: Entity<'_>) -> bool {
    let (Ok(m), Ok(ai), Ok(es), Some(v)) = (
        mobs::require(),
        mob_ai::require(),
        entities::require(),
        e.view(),
    ) else {
        return false;
    };
    let mut s = State::load(m, e);
    let p = pos(v.position);
    let wet = wet(world, e, p);
    if s.stopped() && phase != goal_phase::STOP {
        return false;
    }
    if key == BREATHE {
        return match phase {
            goal_phase::CAN_START | goal_phase::CONTINUE => {
                e.air_supply().is_some_and(|air| air < 140)
            }
            goal_phase::START | goal_phase::TICK => {
                let mut destination = None;
                'scan: for y in p.y..=p.y + 8 {
                    for x in p.x - 1..=p.x + 1 {
                        for z in p.z - 1..=p.z + 1 {
                            if air(world, Pos { x, y, z }) {
                                destination = Some([x as f64 + 0.5, y as f64 + 1., z as f64 + 0.5]);
                                break 'scan;
                            }
                        }
                    }
                }
                ai.walk_to(
                    e,
                    destination.unwrap_or([v.position[0], v.position[1] + 8., v.position[2]]),
                    1.,
                );
                false
            }
            goal_phase::STOP => {
                ai.stop(e);
                false
            }
            _ => false,
        };
    }
    if key == TEMPT || key == MATE {
        let target = if key == TEMPT {
            nearest(world, e, 10., |o| {
                o.registry_id() == "minecraft:player"
                    && o.flags() & entities::ENTITY_ALIVE != 0
                    && m.game_mode(o) != Some(3)
                    && moddedmc_api::equipment::require().is_ok_and(|eq| {
                        [true, false].into_iter().any(|hand| {
                            eq.living_held_item(o, hand)
                                .is_some_and(|id| tagged("item", BREED, &id))
                        })
                    })
            })
        } else if !s.egg && m.age(e) == Some(0) && m.is_in_love(e) == Some(true) {
            nearest(world, e, 8., |o| {
                m.kind(o) == Some(KIND)
                    && m.age(o) == Some(0)
                    && m.is_in_love(o) == Some(true)
                    && !State::load(m, o).egg
            })
        } else {
            None
        };
        match phase {
            goal_phase::CAN_START => target.is_some() && (key != TEMPT || s.tempt_cooldown == 0),
            goal_phase::CONTINUE => target.is_some(),
            goal_phase::TICK => {
                if let Some((id, at)) = target {
                    ai.look_at(e, at);
                    if key == TEMPT && dist(v.position, at) < 6.25 {
                        ai.stop(e);
                    } else {
                        ai.walk_to(e, at, if key == TEMPT { 1.1 } else { 1. });
                    }
                    if key == MATE {
                        s.courtship += 1;
                        if s.courtship >= 60 && dist(v.position, at) < 9. {
                            es.with_entity(world, id, |other| {
                                if m.is_in_love(other) == Some(true) {
                                    m.set_love_ticks(other, 0);
                                    m.set_age(other, 6000);
                                    m.set_love_ticks(e, 0);
                                    m.set_age(e, 6000);
                                    s.partner = Some(Genes::read(&State::load(m, other)));
                                    s.egg = true;
                                    m.award_experience(world, v.position, 1 + random(7) as u32);
                                }
                            });
                            s.courtship = 0;
                        }
                        s.save(m, e);
                    }
                }
                false
            }
            goal_phase::STOP => {
                if key == MATE {
                    s.courtship = 0;
                } else {
                    s.tempt_cooldown = 100;
                }
                s.save(m, e);
                ai.stop(e);
                false
            }
            _ => false,
        }
    } else {
        let in_water_block = water(world, p);
        let wants_water = !in_water_block && s.enter() && v.on_ground && ai.target(e).is_none();
        let wants_land = in_water_block && s.leave();
        if key == LAY_EGG {
            let result = match phase {
                goal_phase::CAN_START => {
                    s.lay_destination = if s.egg {
                        seek(p, 16, 4, |q| air(world, q) && habitat(world, q)).map(center)
                    } else {
                        None
                    };
                    s.lay_destination.is_some()
                }
                goal_phase::CONTINUE => s.egg && s.lay_destination.is_some(),
                goal_phase::START | goal_phase::TICK => {
                    if let Some(at) = s.lay_destination {
                        s.swim = 1000;
                        let reach = e.body().map_or(0.75, |b| b.max[0] - b.min[0]) + 0.5;
                        if !wet
                            && dist(v.position, at) < reach.powi(2)
                            && air(world, pos(at))
                            && habitat(world, pos(at))
                            && lay(world, pos(at), &s)
                        {
                            s.egg = false;
                            s.partner = None;
                            s.lay_destination = None;
                            m.set_love_ticks(e, 600);
                            sound(
                                world,
                                v.position,
                                "minecraft:entity.turtle.lay_egg",
                                0.3,
                                0.9 + random(200) as f32 / 1000.,
                            );
                            if let Ok(fx) = effects::require() {
                                fx.emit_game_event(
                                    world,
                                    "minecraft:block_place",
                                    v.position,
                                    Some(e.id()),
                                );
                            }
                        } else {
                            ai.walk_to(e, at, 1.);
                        }
                    }
                    false
                }
                goal_phase::STOP => {
                    s.lay_destination = None;
                    ai.stop(e);
                    false
                }
                _ => false,
            };
            s.save(m, e);
            return result;
        }
        match phase {
            goal_phase::CAN_START => {
                let site = if key == WATER && wants_water && random(30) == 0 {
                    // AnimalAIFindWater samples offsets -5 through 4 and scans down from y+3.
                    let mut site = None;
                    for _ in 0..15 {
                        let mut q = Pos {
                            x: p.x + random(10) as i32 - 5,
                            y: p.y + 3,
                            z: p.z + random(10) as i32 - 5,
                        };
                        while q.y > 1 && air(world, q) {
                            q.y -= 1;
                        }
                        if water(world, q) {
                            site = Some(q);
                        }
                    }
                    site
                } else if key == WATER && wants_land && random(30) == 0 {
                    seek(p, 23, 7, |q| {
                        air(world, q)
                            && world.block_solid(Pos { y: q.y - 1, ..q }) == Some(true)
                            && (-2..=2).all(|dx| {
                                (-2..=2).all(|dz| {
                                    (-1..=0).all(|dy| {
                                        !water(
                                            world,
                                            Pos {
                                                x: q.x + dx,
                                                y: q.y + dy,
                                                z: q.z + dz,
                                            },
                                        )
                                    })
                                })
                            })
                    })
                } else if key == WANDER
                    && (wet || s.enter())
                    && ai.target(e).is_none()
                    && m.passengers(e).is_empty()
                    && random(30) == 0
                {
                    if wet && random(10) < 3 {
                        let mut q = p;
                        while q.y < p.y + 64 && water(world, q) {
                            q.y += 1;
                        }
                        let surface = Pos { y: q.y - 1, ..q };
                        if air(world, q)
                            && air(world, Pos { y: q.y + 1, ..q })
                            && water(world, surface)
                        {
                            Some(surface)
                        } else {
                            seek(p, 7, 3, |q| water(world, q))
                        }
                    } else {
                        seek(p, 7, 3, |q| {
                            if wet {
                                water(world, q)
                            } else {
                                air(world, q)
                                    && world.block_solid(Pos { y: q.y - 1, ..q }) == Some(true)
                            }
                        })
                    }
                } else if key == LAND_WANDER && !wet && random(60) == 0 {
                    seek(p, 7, 3, |q| {
                        air(world, q) && world.block_solid(Pos { y: q.y - 1, ..q }) == Some(true)
                    })
                } else {
                    None
                };
                *s.destination(key) = site.map(|p| {
                    if key == WATER {
                        [p.x as f64, p.y as f64, p.z as f64]
                    } else {
                        center(p)
                    }
                });
                s.save(m, e);
                s.destination(key).is_some()
            }
            goal_phase::CONTINUE => {
                s.destination(key).is_some()
                    && ai.navigating(e)
                    && (key != WATER || wants_water || wants_land)
            }
            goal_phase::START | goal_phase::TICK => {
                if let Some(at) = *s.destination(key) {
                    ai.walk_to(e, at, 1.);
                    if key == WATER && wants_land && wet && m.movement_collided(e) == Some(true) {
                        let yaw = f64::from(v.yaw).to_radians();
                        e.change(&abi::EntityChange {
                            mask: abi::SET_MOTION,
                            motion: [
                                v.motion[0] - yaw.sin() * 0.2,
                                v.motion[1] + 0.1,
                                v.motion[2] + yaw.cos() * 0.2,
                            ],
                            ..Default::default()
                        });
                    }
                }
                false
            }
            goal_phase::STOP => {
                *s.destination(key) = None;
                s.save(m, e);
                ai.stop(e);
                false
            }
            _ => false,
        }
    }
}
fn stack(id: &str) -> super::MobNbt {
    use fastnbt::Value;
    [
        ("id".into(), Value::String(id.into())),
        ("count".into(), Value::Int(1)),
    ]
    .into_iter()
    .collect()
}
fn bucket_bytes(s: &State) -> Option<Vec<u8>> {
    use fastnbt::Value;
    let mut n = stack(BUCKET);
    let mut stored = s.clone();
    stored.roll = 0;
    stored.limit = 0;
    stored.hide = 0;
    stored.bounce = 0;
    stored.launcher = None;
    stored.swim = -1000;
    stored.destination = None;
    stored.lay_destination = None;
    stored.wander_destination = None;
    stored.land_destination = None;
    stored.swim_progress = 0;
    stored.tempt_cooldown = 0;
    stored.courtship = 0;
    n.insert(
        "components".into(),
        Value::Compound(
            [(
                "minecraft:custom_data".into(),
                Value::Compound(
                    [(
                        "TerrapinData".into(),
                        Value::String(serde_json::to_string(&stored).ok()?),
                    )]
                    .into_iter()
                    .collect(),
                ),
            )]
            .into_iter()
            .collect(),
        ),
    );
    fastnbt::to_bytes(&n).ok()
}
fn bucket_state(bytes: &[u8]) -> Option<State> {
    use fastnbt::Value;
    let n = fastnbt::from_bytes::<super::MobNbt>(bytes).ok()?;
    let Value::Compound(c) = n.get("components")? else {
        return None;
    };
    let Value::Compound(d) = c.get("minecraft:custom_data")? else {
        return None;
    };
    let Value::String(s) = d.get("TerrapinData")? else {
        return None;
    };
    serde_json::from_str(s).ok()
}
pub(super) fn interact(click: &mut UseMob<'_>) -> UseResult {
    let (Some(e), Some(player), Ok(m)) = (click.mob, click.player, mobs::require()) else {
        return UseResult::Pass;
    };
    let Some(bytes) = click.stack.read() else {
        return UseResult::Pass;
    };
    let Ok(n) = fastnbt::from_bytes::<super::MobNbt>(&bytes) else {
        return UseResult::Pass;
    };
    let Some(fastnbt::Value::String(id)) = n.get("id") else {
        return UseResult::Pass;
    };
    if click.stack.count() == 0 {
        return UseResult::Pass;
    }
    if id == "minecraft:water_bucket" {
        if bucket_bytes(&State::load(m, e)).is_none_or(|b| !click.give(&b)) {
            return UseResult::Fail;
        }
        if !click.creative {
            click.stack.shrink(1);
        }
        if let Some(v) = e.view() {
            sound(
                click.world,
                v.position,
                "minecraft:item.bucket.fill_fish",
                1.,
                1.,
            );
        }
        e.discard();
        UseResult::Success
    } else if tagged("item", BREED, id) {
        m.make_persistent(e);
        if m.feed_breeding(e, player, &mut click.stack) {
            UseResult::Success
        } else {
            UseResult::Fail
        }
    } else {
        UseResult::Pass
    }
}
pub(super) fn empty_bucket(click: &mut UseOnBlock<'_>) -> UseResult {
    let (Ok(m), Ok(es), Ok(c)) = (mobs::require(), entities::require(), content::require()) else {
        return UseResult::Fail;
    };
    let Some(&[dx, dy, dz]) = [
        [0, -1, 0],
        [0, 1, 0],
        [0, 0, -1],
        [0, 0, 1],
        [-1, 0, 0],
        [1, 0, 0],
    ]
    .get(usize::from(click.face)) else {
        return UseResult::Fail;
    };
    let p = Pos {
        x: click.position.x + dx,
        y: click.position.y + dy,
        z: click.position.z + dz,
    };
    if click.stack.count() == 0 || (!air(click.world, p) && !water(click.world, p)) {
        return UseResult::Fail;
    }
    let mut before = [0];
    let Some(water) = c.state("minecraft:water[level=0]") else {
        return UseResult::Fail;
    };
    if !click.world.read(&[p], &mut before) {
        return UseResult::Fail;
    }
    let changed = before[0] != water;
    if changed && !write(click.world, p, water) {
        return UseResult::Fail;
    }
    let Some(id) = m.spawn(click.world, KIND, center(p)) else {
        if changed {
            write(click.world, p, before[0]);
        }
        return UseResult::Fail;
    };
    es.with_entity(click.world, id, |e| {
        m.make_persistent(e);
        let mut s = click
            .stack
            .read()
            .and_then(|b| bucket_state(&b))
            .unwrap_or_default();
        s.from_bucket = true;
        s.save(m, e);
    });
    if !click.creative {
        if fastnbt::to_bytes(&stack("minecraft:bucket"))
            .ok()
            .is_none_or(|b| !click.give(&b))
        {
            es.with_entity(click.world, id, |e| e.discard());
            if changed {
                write(click.world, p, before[0]);
            }
            return UseResult::Fail;
        }
        click.stack.shrink(1);
    }
    sound(
        click.world,
        center(p),
        "minecraft:item.bucket.empty_fish",
        1.,
        1.,
    );
    UseResult::Success
}
fn lay(world: World<'_>, p: Pos, parent: &State) -> bool {
    let Ok(content) = content::require() else {
        return false;
    };
    let (Some(air), Some(egg)) = (
        content.state("minecraft:air"),
        content.state("alexsmobs:terrapin_egg[eggs=3,hatch=0]"),
    ) else {
        return false;
    };
    let first = Genes::read(parent);
    let parents = Parents {
        first,
        second: parent.partner.unwrap_or(first),
    };
    if !super::replace_block(world, p, air, egg) {
        return false;
    }
    if let Some(snapshot) = world.entity_snapshot(p)
        && snapshot.state == egg
        && super::compare_block_entity_fields(world, p, &snapshot, &parents)
    {
        return true;
    }
    super::replace_block(world, p, egg, air);
    false
}

fn egg_props(desc: &str) -> Option<(u32, u32)> {
    let props = desc
        .strip_prefix("alexsmobs:terrapin_egg[")?
        .strip_suffix(']')?;
    let get = |key| {
        props.split(',').find_map(|p| {
            p.split_once('=')
                .filter(|(k, _)| *k == key)
                .and_then(|(_, v)| v.parse::<u32>().ok())
        })
    };
    let (eggs, hatch) = (get("eggs")?, get("hatch")?);
    ((1..=4).contains(&eggs) && hatch <= 2).then_some((eggs, hatch))
}
// Java's celestial angle is a cosine-smoothed day fraction.
fn can_grow(ticks: i64, roll: u64) -> bool {
    let fraction = (ticks.rem_euclid(24000) as f64 / 24000. - 0.25).rem_euclid(1.);
    let angle = (2. * fraction + (1. - (fraction * std::f64::consts::PI).cos()) / 2.) / 3.;
    (angle > 0.65 && angle < 0.69) || roll == 0
}
pub(super) fn hatch(world: World<'_>, p: Pos, state: u32) {
    let roll = random(15);
    if !habitat(world, p)
        || !world
            .day_time()
            .map_or(roll == 0, |t| can_grow(t.ticks, roll))
    {
        return;
    }
    let (Ok(c), Ok(m), Ok(es)) = (content::require(), mobs::require(), entities::require()) else {
        return;
    };
    let Some((eggs, hatch)) = c.describe_state(state).as_deref().and_then(egg_props) else {
        return;
    };
    if hatch < 2 {
        if let Some(next) = c.state(&format!("{EGG}[eggs={eggs},hatch={}]", hatch + 1))
            && world.compare_state(p, state, next)
        {
            world.emit_game_event("minecraft:block_destroy", center(p), None);
            sound(
                world,
                center(p),
                "minecraft:block.turtle_egg.crack",
                0.7,
                1.,
            );
        }
    } else if let Some(air) = c.state("minecraft:air") {
        let parents = if let Some(snapshot) = world.entity_snapshot(p) {
            if snapshot.state != state || !world.compare_replace_entity(p, &snapshot, air, None) {
                return;
            }
            fastnbt::from_bytes::<Parents>(&snapshot.nbt).ok()
        } else {
            if !super::replace_block(world, p, state, air) {
                return;
            }
            None
        };
        world.emit_game_event("minecraft:block_destroy", center(p), None);
        super::caiman::egg_fragments(world, p, state, eggs);
        sound(
            world,
            center(p),
            "minecraft:block.turtle_egg.hatch",
            0.7,
            1.,
        );
        for j in 0..eggs {
            if let Some(id) = m.spawn(
                world,
                KIND,
                [
                    p.x as f64 + 0.3 + j as f64 * 0.2,
                    p.y as f64,
                    p.z as f64 + 0.3,
                ],
            ) {
                es.with_entity(world, id, |e| {
                    m.set_age(e, -24000);
                    m.make_persistent(e);
                    let mut state = State {
                        from_bucket: true,
                        ..Default::default()
                    };
                    if let Some(parents) = &parents {
                        parents.first.inherit(parents.second, &mut state);
                    }
                    state.save(m, e);
                });
            }
        }
    }
}
fn death(_: World<'_>, e: Entity<'_>) {
    if let Ok(l) = mobs::require_loot() {
        l.suppress(e);
    }
}
pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    water(world, check.position)
}
pub fn require() -> Result<(), InterfaceUnavailable> {
    content::require()?.require_native_block_loot()?;
    interaction::require()?.require_extension(InteractionExtension::BlockItemPlaced)?;
    interaction::require()?.require_extension(InteractionExtension::HandBlockStateTransaction)?;
    mobs::require_loot()?;
    mobs::require_lifecycle()?;
    mobs::require_presentation()?;
    moddedmc_api::equipment::require()?.require_living_hands()?;
    effects::require()?.require_mob_sounds()?;
    mob_ai::require_goal_control()?;
    tags::require()?;
    entities::require()?.require_extension(entities::EntitiesExtension::WaterContact)?;
    Ok(())
}
pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let m = mobs::require().map_err(missing)?;
    m.add_mob(
        reg,
        &Mob {
            id: KIND,
            carrier: "minecraft:turtle",
            attributes: &[
                ("minecraft:max_health", 10.),
                ("minecraft:armor", 10.),
                ("minecraft:movement_speed", 0.1_f32 as f64),
                ("minecraft:attack_damage", 2.),
                ("minecraft:follow_range", 16.),
            ],
        },
    )?;
    entities::require().map_err(missing)?.mob_geometry(
        reg,
        KIND,
        [0.75, 0.45, 0.3825],
        false,
        "",
    )?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: "minecraft:river|biomesoplenty:tundra_bog|terralith:warm_river",
            category: SpawnCategory::WaterAmbient,
            weight: 4,
            min_count: 1,
            max_count: 2,
            location: SpawnLocation::InWater,
            carrier_rules: false,
        },
        super::spawn_rule,
    )?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, KIND)?;
    for (key, priority, controls) in [
        (BREATHE, 0, goal_control::MOVE | goal_control::LOOK),
        (MATE, 1, goal_control::MOVE | goal_control::LOOK),
        (LAY_EGG, 1, goal_control::MOVE | goal_control::LOOK),
        (TEMPT, 2, goal_control::MOVE | goal_control::LOOK),
        (WATER, 3, goal_control::MOVE | goal_control::LOOK),
        (WANDER, 4, goal_control::MOVE),
        (LAND_WANDER, 7, goal_control::MOVE),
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
    m.on_death(reg, KIND, death)?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "",
        "alexsmobs:terrapin_hurt",
        "alexsmobs:terrapin_hurt",
        "",
    )?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        KIND,
        0,
        Some(super::pack5::lifecycle_tick),
        None,
    )?;
    items::require().map_err(missing)?.add_item(
        reg,
        &Item {
            id: BUCKET,
            display_name: "Bucket of Terrapin",
            carrier: "minecraft:water_bucket",
            model: "minecraft:item/water_bucket",
        },
    )?;
    interaction::require()
        .map_err(missing)?
        .on_use_mob(reg, KIND, super::pack2::use_mob)?;
    let c = content::require().map_err(missing)?;
    c.on_native_block_loot(reg, egg_loot)?;
    interaction::require()
        .map_err(missing)?
        .on_block_item_placed(reg, egg_placed)?;
    let props: Vec<_> = (1..=4)
        .flat_map(|eggs| (0..=2).map(move |hatch| format!("eggs={eggs},hatch={hatch}")))
        .collect();
    let physical: Vec<_> = props
        .iter()
        .map(|p| format!("minecraft:turtle_egg[{p}]"))
        .collect();
    let states: Vec<_> = props
        .iter()
        .zip(&physical)
        .map(|(properties, physical)| content::State {
            properties,
            physical,
            model: "minecraft:block/turtle_egg",
            rotating_model: "",
            x: 0,
            y: 0,
            orientation: [0., 0., 0., 1.],
            shape: &[],
        })
        .collect();
    c.add_block(
        reg,
        &Block {
            id: EGG,
            display_name: "Terrapin Egg",
            entity: EGG,
            item_model: "minecraft:item/turtle_egg",
            states: &states,
        },
        None,
    )?;
    c.set_block_material(
        reg,
        EGG,
        &BlockMaterial {
            template: "minecraft:turtle_egg",
            hardness: Some(0.5),
            map_color: Some("sand"),
        },
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn swim_timer_resets_on_crossing_and_uses_release_thresholds() {
        let mut s = State::default();
        assert!(s.enter());
        s.swim_tick(true);
        assert_eq!(s.swim, 0);
        for _ in 0..600 {
            s.swim_tick(true);
        }
        assert!(!s.leave());
        s.swim_tick(true);
        assert!(s.leave());
        s.swim_tick(false);
        assert_eq!(s.swim, 0);
        for _ in 0..999 {
            s.swim_tick(false);
        }
        assert!(!s.enter());
        s.swim_tick(false);
        assert!(s.enter());
        s.egg = true;
        assert!(!s.enter());
        assert!(s.leave());
    }
    #[test]
    fn stomp_spin_and_bounce_timers() {
        let mut s = State::default();
        s.stomp(7, 90., 39, false);
        assert_eq!(s.hide, 79);
        assert_eq!(s.limit, 0);
        s.stomp(7, 90., 99, true);
        assert_eq!(s.limit, 199);
        assert_eq!(s.launcher, Some(7));
        assert!(s.spin_tick(0));
        let delta = spin_delta(s.yaw, false, [0.; 2]);
        assert!((delta[0] + 0.5).abs() < 1e-6 && delta[1].abs() < 1e-6);
        assert!((spin_delta(0., true, [0.; 2])[1] - 0.3).abs() < 1e-6);
        s.collision(true, 0);
        assert_eq!(s.yaw, -90.);
        assert_eq!(s.bounce, 10);
        s.collision(false, 0);
        assert_eq!(s.limit, 169);
        s.roll = s.limit;
        assert!(!s.spin_tick(29));
        assert_eq!(s.hide, 39);
        assert_eq!(s.launcher, None);
        assert_eq!(spin_damage(0), 4.);
        assert!(spin_damage(3999) < 8.);
    }
    #[test]
    fn retreat_is_not_launched_by_a_second_player_in_the_same_tick() {
        let mut s = State::default();
        s.stomp(1, 0., 0, false);
        s.stomp(2, 90., 0, false);
        assert_eq!(s.hide, 80);
        assert_eq!(s.limit, 0);
        s.stomp(2, 90., 0, true);
        assert_eq!(s.launcher, Some(2));
        for _ in 0..5 {
            assert_eq!(s.step_height(true), 1.);
        }
        for _ in 0..4 {
            assert_eq!(s.step_height(false), 1.);
        }
        assert_eq!(s.step_height(false), 0.6);
    }
    #[test]
    fn egg_growth_uses_night_window_or_random_roll() {
        assert!(can_grow(21600, 14));
        assert!(can_grow(-2400, 14));
        assert!(!can_grow(6000, 14));
        assert!(can_grow(6000, 0));
    }
    #[test]
    fn variants_egg_states_and_bucket_persistence() {
        assert_eq!(variant(0), 0);
        assert_eq!(variant(800), 1);
        assert_eq!(variant(2900), 3);
        assert_eq!(variant(2905), 4);
        let s = State {
            egg: true,
            hide: 40,
            ..Default::default()
        };
        let r = bucket_state(&bucket_bytes(&s).unwrap()).unwrap();
        assert_eq!(s.colors, r.colors);
        assert_eq!(s.variant, r.variant);
        assert!(r.egg);
        assert_eq!(r.hide, 0);
        assert_eq!(
            egg_props("alexsmobs:terrapin_egg[eggs=3,hatch=2]"),
            Some((3, 2))
        );
        assert_eq!(egg_props("alexsmobs:terrapin_egg[eggs=5,hatch=2]"), None);
    }
}
