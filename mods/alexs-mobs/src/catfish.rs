//! Alex's Mobs 1.22.9: catfish.
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, World},
    effects,
    entities::{self, Entity},
    interaction::{self, UseMob, UseOnBlock, UseResult},
    items::{self, Item},
    mob_ai::{self, Goal, goal_control, goal_phase, native_goal_kind},
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    stacks, tags,
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:catfish";
pub const WATER: u64 = 0x4341_5401;
pub const FOOD: u64 = 0x4341_5402;
pub const TEMPT: u64 = 0x4341_5403;
pub const LANTERN: u64 = 0x4341_5404;
pub const BOTTOM: u64 = 0x4341_5405;
const BIOMES: &str = "minecraft:swamp|minecraft:river|terralith:orchid_swamp|terralith:ice_marsh|terralith:warm_river";
const HUGE: &str =
    "minecraft:swamp|minecraft:mangrove_swamp|terralith:orchid_swamp|terralith:ice_marsh";
const BUCKETS: [&str; 3] = [
    "alexsmobs:small_catfish_bucket",
    "alexsmobs:medium_catfish_bucket",
    "alexsmobs:large_catfish_bucket",
];
const LOOT: [&str; 3] = [
    "alexsmobs:entities/catfish",
    "alexsmobs:entities/catfish_medium",
    "alexsmobs:entities/catfish_large",
];
const VARIANTS: [&str; 3] = ["small", "medium", "large"];
const TEMPT_TAG: &str = "alexsmobs:catfish_item_fascinations";
const BLOCK_TAG: &str = "alexsmobs:catfish_block_fascinations";
const IGNORE_TAG: &str = "alexsmobs:catfish_ignore_eating";

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Swallowed {
    kind: String,
    nbt: Vec<u8>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
struct State {
    size: usize,
    initialized: bool,
    from_bucket: bool,
    items: Vec<Vec<u8>>,
    swallowed: Option<Swallowed>,
    spit: u8,
    eat_cooldown: u8,
    food_delay: u8,
    lantern_delay: u8,
    chill: u8,
    food: Option<i32>,
    lantern: Option<[i32; 3]>,
    wander: Option<[f64; 3]>,
    water: Option<[f64; 3]>,
    bucket_health: Option<f32>,
}
impl Default for State {
    fn default() -> Self {
        Self {
            size: 0,
            initialized: false,
            from_bucket: false,
            items: Vec::new(),
            swallowed: None,
            spit: 0,
            eat_cooldown: 0,
            food_delay: 50,
            lantern_delay: 70,
            chill: 0,
            food: None,
            lantern: None,
            wander: None,
            water: None,
            bucket_health: None,
        }
    }
}
impl State {
    fn load(e: Entity<'_>) -> Self {
        let mut s: Self = mobs::require()
            .ok()
            .and_then(|m| m.state(e))
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        s.size = s.size.min(2);
        s
    }
    fn save(&self, e: Entity<'_>) -> bool {
        let (Ok(m), Ok(b)) = (mobs::require(), serde_json::to_vec(self)) else {
            return false;
        };
        m.set_state(e, &b)
    }
    fn capacity(&self) -> usize {
        [3, 9, 0][self.size]
    }
    fn full(&self) -> bool {
        if self.size == 2 {
            self.swallowed.is_some()
        } else {
            self.items.len() >= self.capacity()
        }
    }
    fn occupied(&self) -> bool {
        !self.items.is_empty() || self.swallowed.is_some()
    }
    fn timers(&mut self) {
        self.spit = self.spit.saturating_sub(1);
        self.eat_cooldown = self.eat_cooldown.saturating_sub(1);
    }
    fn start_spit(&mut self, roll: u64) {
        self.spit = 10;
        self.eat_cooldown = 60 + (roll % 60) as u8;
    }
    fn start_lantern_chill(&mut self, roll: u64) {
        // Java ends the goal when the post-incremented counter exceeds its maximum.
        self.chill = 11 + (roll % 20) as u8;
    }
    fn chill_at_lantern(&mut self) -> bool {
        if self.chill == 0 {
            return false;
        }
        self.chill -= 1;
        true
    }
}
fn choose_size(medium: u64, large: u64, eligible: bool) -> usize {
    if large < 10 && eligible {
        2
    } else {
        usize::from(medium < 35)
    }
}
fn dimensions(size: usize) -> [f64; 2] {
    [[0.9, 0.6], [1.25, 0.9], [1.9, 0.9]][size]
}
fn health(size: usize) -> f32 {
    10. * (size + 1) as f32
}
fn random(n: u64) -> u64 {
    super::random(n)
}
fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    super::pack2_items::distance(a, b)
}
fn pos(a: [f64; 3]) -> Pos {
    Pos {
        x: a[0].floor() as i32,
        y: a[1].floor() as i32,
        z: a[2].floor() as i32,
    }
}
fn center(p: Pos) -> [f64; 3] {
    [
        f64::from(p.x) + 0.5,
        f64::from(p.y) + 0.5,
        f64::from(p.z) + 0.5,
    ]
}
fn from_xyz([x, y, z]: [i32; 3]) -> Pos {
    Pos { x, y, z }
}
fn water(world: World<'_>, p: Pos) -> bool {
    world
        .fluid_id(p)
        .is_some_and(|f| matches!(f.as_str(), "minecraft:water" | "minecraft:flowing_water"))
}
fn wet(world: World<'_>, e: Entity<'_>, p: Pos) -> bool {
    e.water_contact().map_or_else(|| water(world, p), |v| v.0)
}
fn block(world: World<'_>, p: Pos) -> Option<String> {
    let mut state = [0];
    world.read(&[p], &mut state).then_some(())?;
    let desc = content::require().ok()?.describe_state(state[0])?;
    Some(desc.split('[').next()?.to_owned())
}
fn tagged(reg: &str, tag: &str, id: &str) -> bool {
    tags::require().is_ok_and(|t| t.contains(reg, tag, id))
}
fn sound(world: World<'_>, at: [f64; 3], s: &State, id: &str) {
    if let Ok(fx) = effects::require() {
        fx.play_sound(
            world,
            at,
            id,
            5,
            1.,
            (((3 - s.size) as f32) * 0.33).sqrt() * 1.2,
        );
    }
}
fn mouth(v: abi::EntityView, size: usize) -> [f64; 3] {
    let [w, h] = dimensions(size);
    let pitch = f64::from(v.pitch).to_radians();
    let yaw = f64::from(v.yaw).to_radians();
    let y = h * 0.25 * pitch.cos() + w * 0.8 * pitch.sin();
    let z = w * 0.8 * pitch.cos() - h * 0.25 * pitch.sin();
    [
        v.position[0] - z * yaw.sin(),
        v.position[1] + y,
        v.position[2] + z * yaw.cos(),
    ]
}
fn pull(e: Entity<'_>, at: [f64; 3]) {
    if let Some(v) = e.view() {
        let d = distance(v.position, at);
        if d > 1e-6 {
            let mut motion = v.motion;
            for i in 0..3 {
                motion[i] += (at[i] - v.position[i]) * 0.1 / d;
            }
            e.change(&abi::EntityChange {
                mask: abi::SET_MOTION,
                motion,
                ..Default::default()
            });
        }
    }
}
fn init(world: World<'_>, e: Entity<'_>, s: &mut State, egg: bool, rolls: [u64; 2]) {
    let eligible = egg
        || e.view()
            .is_some_and(|v| world.in_biome(pos(v.position), HUGE) == Some(true));
    s.size = choose_size(rolls[0], rolls[1], eligible);
    s.initialized = true;
    apply_size(e, s);
    s.save(e);
}
fn refresh_dimensions(e: Entity<'_>, size: usize) {
    let [width, height] = dimensions(size).map(|value| value as f32);
    e.set_mob_dimensions([width, height, height * 0.85]);
}

fn apply_size(e: Entity<'_>, s: &State) {
    refresh_dimensions(e, s.size);
    if let Ok(h) = mobs::require_health() {
        h.set_attribute(e, "minecraft:max_health", f64::from(health(s.size)));
        h.set(
            e,
            s.bucket_health
                .unwrap_or(health(s.size))
                .min(health(s.size)),
        );
    }
}
fn spawned(
    world: World<'_>,
    e: Entity<'_>,
    reason: u32,
    mut random: moddedmc_api::equipment::SpawnRandom<'_>,
) {
    use moddedmc_api::equipment::vanilla_spawn_reason as spawn;
    // Legacy direct spawns include bucket releases, which restore a saved state themselves.
    if reason == spawn::EVENT || reason == spawn::BUCKET {
        return;
    }
    let rolls = [random.next_f32(), random.next_f32()].map(|roll| (roll * 100.0) as u64);
    init(
        world,
        e,
        &mut State::default(),
        reason == spawn::SPAWN_ITEM_USE,
        rolls,
    );
}
pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    world.fluid_id(check.position).as_deref() == Some("minecraft:water")
}
fn spit(world: World<'_>, e: Entity<'_>, s: &mut State) {
    s.start_spit(random(60));
    let Some(v) = e.view() else {
        return;
    };
    let at = mouth(v, s.size);
    if let Some(prey) = &s.swallowed {
        if let (Ok(storage), Ok(es), Ok(m), Ok(h)) = (
            mobs::require_storage(),
            entities::require(),
            mobs::require(),
            mobs::require_health(),
        ) && let Some(id) = storage.restore(world, &prey.kind, &prey.nbt, at)
        {
            es.with_entity(world, id, |other| {
                if let Some((_, max)) = m.health(other) {
                    h.set(other, (max * 0.25).max(2.));
                }
                other.change(&abi::EntityChange {
                    mask: abi::SET_YAW,
                    yaw: random(360) as f32 - 180.,
                    ..Default::default()
                });
            });
            s.swallowed = None;
        }
    } else if let Some(stack) = s.items.first()
        && stacks::require().is_ok_and(|st| st.spawn(world, at, [0.; 3], stack).is_some())
    {
        // shortcut: host item spawning uses the default pickup delay, not Java's 30 ticks.
        s.items.remove(0);
    }
}
pub fn hurt(world: World<'_>, e: Entity<'_>) {
    let mut s = State::load(e);
    spit(world, e, &mut s);
    s.save(e);
}
fn death(world: World<'_>, e: Entity<'_>) {
    let mut s = State::load(e);
    if let Ok(l) = mobs::require_loot() {
        l.select_default(e, LOOT[s.size]);
    }
    if s.size == 2 {
        spit(world, e, &mut s);
    } else if let (Some(v), Ok(st)) = (e.view(), stacks::require()) {
        s.items
            .retain(|stack| st.spawn(world, v.position, [0.; 3], stack).is_none());
    }
    s.save(e);
}
pub fn tick(world: World<'_>, e: Entity<'_>) {
    let Some(v) = e.view() else {
        return;
    };
    let mut s = State::load(e);
    if !s.initialized {
        init(world, e, &mut s, false, [random(100), random(100)]);
    }
    if e.age() == Some(1) {
        refresh_dimensions(e, s.size);
        if let Ok(g) = mob_ai::require_goal_control() {
            g.add(e, native_goal_kind::ESCAPE_DANGER, 2, 1., "");
        }
    }
    s.timers();
    if s.occupied() {
        let [width, height] = dimensions(s.size);
        let radius = (width / 2.).ceil() as i32;
        let vertical = (height / 2.).ceil() as i32;
        let p = pos(v.position);
        let mut pickle = None;
        'search: for x in -radius..=radius {
            for y in -vertical..=vertical {
                for z in -radius..=radius {
                    let q = Pos {
                        x: p.x + x,
                        y: p.y + y,
                        z: p.z + z,
                    };
                    if block(world, q).as_deref() == Some("minecraft:sea_pickle") {
                        pickle = Some(q);
                        break 'search;
                    }
                }
            }
        }
        if let Some(q) = pickle {
            if s.spit == 0 {
                if let Ok(fx) = effects::require() {
                    fx.emit_game_event(world, "minecraft:eat", v.position, Some(e.id()));
                }
                sound(world, v.position, &s, "minecraft:entity.player.burp");
            }
            if let Ok(ai) = mob_ai::require() {
                ai.look_at(e, center(q));
            }
            spit(world, e, &mut s);
        }
    }
    if let Ok(p) = mobs::require_presentation() {
        p.set(
            world,
            e,
            if s.spit > 0 { "spit" } else { "" },
            VARIANTS[s.size],
        );
    }
    s.save(e);
}
fn food_kind(s: &State, e: Entity<'_>) -> bool {
    let (Some(v), Some(b)) = (e.view(), e.body()) else {
        return false;
    };
    if s.size < 2 {
        return v.kind & entities::ENTITY_ITEM != 0 && e.age().is_some_and(|a| a > 35);
    }
    if v.kind & entities::ENTITY_LIVING == 0
        || v.kind & entities::ENTITY_PLAYER != 0
        || b.max[1] - b.min[1] > 1.
        || tagged("entity_type", IGNORE_TAG, e.registry_id())
    {
        return false;
    }
    // shortcut: mob_storage currently supports registered mobs and native villagers only.
    // Never discard a vanilla entity that the host cannot restore.
    mobs::require()
        .ok()
        .and_then(|m| m.kind(e))
        .map_or(e.registry_id() == "minecraft:villager", |kind| {
            kind != KIND && !tagged("entity_type", IGNORE_TAG, kind)
        })
}
fn nearest(
    world: World<'_>,
    e: Entity<'_>,
    radius: f64,
    predicate: impl Fn(Entity<'_>) -> bool,
) -> Option<i32> {
    let es = entities::require().ok()?;
    let at = e.view()?.position;
    es.entities_in(
        world,
        at.map(|x| x - radius),
        at.map(|x| x + radius),
        e.id(),
    )
    .into_iter()
    .filter_map(|id| {
        es.with_entity(world, id, |other| {
            let v = other.view()?;
            (other.flags() & entities::ENTITY_ALIVE != 0 && predicate(other))
                .then_some((id, distance(at, v.position)))
        })
        .flatten()
    })
    .min_by(|a, b| a.1.total_cmp(&b.1))
    .map(|(id, _)| id)
}
fn set_count(bytes: &[u8], count: u32) -> Option<Vec<u8>> {
    let mut n: super::MobNbt = fastnbt::from_bytes(bytes).ok()?;
    n.insert("count".into(), fastnbt::Value::Int(count as i32));
    fastnbt::to_bytes(&n).ok()
}
fn stack_id(bytes: &[u8]) -> Option<String> {
    let n: super::MobNbt = fastnbt::from_bytes(bytes).ok()?;
    match n.get("id")? {
        fastnbt::Value::String(id) => Some(id.clone()),
        _ => None,
    }
}
fn accept_item(s: &State, bytes: &[u8], st: stacks::ItemStacks) -> Option<Vec<Vec<u8>>> {
    let info = st.info(bytes)?;
    let id = stack_id(bytes)?;
    let mut items = s.items.clone();
    let mut remaining = info.count;
    for item in &mut items {
        if stack_id(item).as_deref() == Some(id.as_str())
            && st.matches_components(item, bytes, true, true) == Some(true)
        {
            let old = st.info(item)?;
            let add = remaining.min(old.max_count.saturating_sub(old.count));
            if add > 0 {
                *item = set_count(item, old.count + add)?;
                remaining -= add;
            }
        }
    }
    while remaining > 0 && items.len() < s.capacity() {
        let add = remaining.min(info.max_count);
        if add == 0 {
            return None;
        }
        items.push(set_count(bytes, add)?);
        remaining -= add;
    }
    (remaining == 0).then_some(items)
}
fn swallow(world: World<'_>, fish: Entity<'_>, prey: Entity<'_>, s: &mut State) {
    if s.full() {
        return;
    }
    let mut next = s.clone();
    if s.size == 2 {
        let Some(kind) = mobs::require().ok().and_then(|m| m.kind(prey)).or_else(|| {
            (prey.registry_id() == "minecraft:villager").then_some("minecraft:villager")
        }) else {
            return;
        };
        let Some(nbt) = mobs::require_storage().ok().and_then(|st| st.save(prey)) else {
            return;
        };
        next.swallowed = Some(Swallowed {
            kind: kind.into(),
            nbt,
        });
    } else {
        let Ok(st) = stacks::require() else {
            return;
        };
        let Some(bytes) = st.entity_stack(prey) else {
            return;
        };
        let Some(items) = accept_item(s, &bytes, st) else {
            return;
        };
        next.items = items;
    }
    // Reject contents that cannot fit the host's saved state or bucket NBT before
    // removing the source entity. A failed removal leaves the old state intact.
    if bucket_bytes(&next).is_none_or(|b| b.len() > abi::MAX_STACK_BYTES) || !next.save(fish) {
        return;
    }
    if !prey.discard() {
        s.save(fish);
        return;
    }
    *s = next;
    if let Ok(m) = mobs::require() {
        m.make_persistent(fish);
    }
    if let Some(v) = fish.view() {
        if let Ok(fx) = effects::require() {
            fx.emit_game_event(world, "minecraft:eat", v.position, Some(fish.id()));
        }
        sound(world, v.position, s, "minecraft:entity.generic.eat");
    }
}
fn random_water(world: World<'_>, p: Pos, radius: i32, vertical: i32) -> Option<Pos> {
    for _ in 0..10 {
        let offset = |r: i32| random((2 * r + 1) as u64) as i32 - r;
        let q = Pos {
            x: p.x + offset(radius),
            y: p.y + offset(vertical),
            z: p.z + offset(radius),
        };
        if water(world, q) && world.block_solid(q) == Some(false) {
            return Some(q);
        }
    }
    None
}
fn bottom(world: World<'_>, mut p: Pos) -> [f64; 3] {
    while p.y > 1 && water(world, p) && world.block_solid(p) == Some(false) {
        p.y -= 1;
    }
    p.y += 1;
    for _ in 0..(1 + random(3)) {
        if !water(world, p) || world.block_solid(p) != Some(false) {
            break;
        }
        p.y += 1;
    }
    center(p)
}
fn lantern_offsets(radius: i32) -> impl Iterator<Item = (i32, i32)> {
    let signed = |i: i32| if i % 2 == 0 { -i / 2 } else { (i + 1) / 2 };
    (0..=2 * radius).map(signed).flat_map(move |dx| {
        (0..=2 * radius)
            .map(signed)
            .filter(move |dz| dx.abs().max(dz.abs()) == radius)
            .map(move |dz| (dx, dz))
    })
}

fn find_lantern(world: World<'_>, e: Entity<'_>, p: Pos) -> Option<[i32; 3]> {
    let mut eye = e.view()?.position;
    eye[1] += e.eye_height().unwrap_or(0.5);
    for dy in -9..=1 {
        for radius in 0_i32..16 {
            for (dx, dz) in lantern_offsets(radius) {
                let q = Pos {
                    x: p.x + dx,
                    y: p.y + dy,
                    z: p.z + dz,
                };
                if block(world, q).is_some_and(|id| tagged("block", BLOCK_TAG, &id))
                    && world
                        .raycast(eye, center(q), Some(e.id()))
                        .is_some_and(|(b, _)| b == Some(q))
                {
                    return Some([q.x, q.y, q.z]);
                }
            }
        }
    }
    None
}
pub fn owns(key: u64) -> bool {
    matches!(key, WATER | FOOD | TEMPT | LANTERN | BOTTOM)
}
pub fn goal(phase: u32, key: u64, world: World<'_>, e: Entity<'_>) -> bool {
    let (Ok(ai), Ok(es), Some(v)) = (mob_ai::require(), entities::require(), e.view()) else {
        return false;
    };
    let mut s = State::load(e);
    if !s.initialized {
        return false;
    }
    let p = pos(v.position);
    let in_water = wet(world, e, p);
    let result = match (key, phase) {
        (FOOD, goal_phase::CAN_START) => {
            if !in_water || s.eat_cooldown > 0 {
                false
            } else if s.food_delay > 0 {
                s.food_delay -= 1;
                false
            } else {
                s.food_delay = 50 + random(50) as u8;
                s.food = if s.full() {
                    None
                } else {
                    nearest(world, e, 8., |o| food_kind(&s, o))
                };
                s.food.is_some()
            }
        }
        (FOOD, goal_phase::CONTINUE) => {
            !s.full()
                && s.food.is_some_and(|id| {
                    es.with_entity(world, id, |o| o.flags() & entities::ENTITY_ALIVE != 0)
                        .unwrap_or(false)
                })
        }
        (FOOD, goal_phase::TICK) => {
            if let Some(id) = s.food {
                es.with_entity(world, id, |other| {
                    if let (Some(o), Some(b)) = (other.view(), other.body()) {
                        let mut at = o.position;
                        at[1] += (b.max[1] - b.min[1]) * 0.5;
                        ai.walk_to(e, at, 1.);
                        let reach = dimensions(s.size)[0] * 0.65 + b.max[0] - b.min[0];
                        let d = distance(v.position, o.position);
                        if d < reach + 3.
                            && world
                                .raycast(v.position, at, Some(e.id()))
                                .is_some_and(|(block, _)| block.is_none())
                        {
                            pull(other, mouth(v, s.size));
                            if d < reach && food_kind(&s, other) {
                                swallow(world, e, other, &mut s);
                            }
                        }
                    }
                });
            }
            false
        }
        (FOOD, goal_phase::STOP) => {
            s.food = None;
            s.food_delay = 5;
            ai.stop(e);
            false
        }
        (TEMPT, _) => {
            let target = nearest(world, e, 10., |o| {
                o.player_selected_slot()
                    .and_then(|slot| o.player_inventory_item(slot))
                    .is_some_and(|id| tagged("item", TEMPT_TAG, &id))
            });
            match phase {
                goal_phase::CAN_START | goal_phase::CONTINUE => target.is_some(),
                goal_phase::TICK => {
                    if let Some(id) = target {
                        es.with_entity(world, id, |o| {
                            if let Some(o) = o.view() {
                                ai.look_at(e, o.position);
                                if distance(v.position, o.position) < 2.5 {
                                    ai.stop(e);
                                } else {
                                    ai.walk_to(e, o.position, 1.);
                                }
                            }
                        });
                    }
                    false
                }
                goal_phase::STOP => {
                    ai.stop(e);
                    false
                }
                _ => false,
            }
        }
        (LANTERN, goal_phase::CAN_START) => {
            if !in_water {
                false
            } else if s.lantern_delay > 0 {
                s.lantern_delay -= 1;
                false
            } else {
                s.lantern_delay = 70 + random(70) as u8;
                s.lantern = if s.full() {
                    None
                } else {
                    find_lantern(world, e, p)
                };
                s.lantern.is_some()
            }
        }
        (LANTERN, goal_phase::CONTINUE) => {
            !s.full()
                && s.lantern.is_some_and(|xyz| {
                    let q = from_xyz(xyz);
                    distance(v.position, center(q)) < 16.
                        && block(world, q).is_some_and(|id| tagged("block", BLOCK_TAG, &id))
                })
        }
        (LANTERN, goal_phase::START) => {
            s.start_lantern_chill(random(20));
            false
        }
        (LANTERN, goal_phase::TICK) => {
            if let Some(xyz) = s.lantern {
                let at = center(from_xyz(xyz));
                ai.walk_to(e, at, 1.);
                if distance(v.position, at).powi(2) < 1. + dimensions(s.size)[0] * 0.6 {
                    pull(e, at);
                    if !s.chill_at_lantern() {
                        s.lantern = None;
                    }
                }
            }
            false
        }
        (LANTERN, goal_phase::STOP) => {
            s.lantern = None;
            ai.stop(e);
            false
        }
        (WATER, goal_phase::CAN_START) => {
            s.water = if !in_water && v.on_ground {
                (-2..=2)
                    .flat_map(|y| {
                        (-2..=2).flat_map(move |x| {
                            (-2..=2).map(move |z| Pos {
                                x: p.x + x,
                                y: p.y + y,
                                z: p.z + z,
                            })
                        })
                    })
                    .filter(|q| water(world, *q))
                    .min_by(|a, b| {
                        distance(v.position, center(*a))
                            .total_cmp(&distance(v.position, center(*b)))
                    })
                    .map(center)
            } else {
                None
            };
            s.water.is_some()
        }
        (BOTTOM, goal_phase::CAN_START) => {
            s.wander = if in_water && random(7) == 0 {
                random_water(world, p, 10, 7).map(|q| bottom(world, q))
            } else {
                None
            };
            s.wander.is_some()
        }
        (WATER, goal_phase::CONTINUE) => !in_water && s.water.is_some() && ai.navigating(e),
        (BOTTOM, goal_phase::CONTINUE) => in_water && s.wander.is_some() && ai.navigating(e),
        (WATER | BOTTOM, goal_phase::START) => {
            if let Some(at) = if key == WATER { s.water } else { s.wander } {
                ai.walk_to(e, at, 1.);
            }
            false
        }
        (WATER | BOTTOM, goal_phase::STOP) => {
            if key == WATER {
                s.water = None;
            } else {
                s.wander = None;
            }
            ai.stop(e);
            false
        }
        _ => false,
    };
    s.save(e);
    result
}
fn stack(id: &str) -> super::MobNbt {
    [
        ("id".into(), fastnbt::Value::String(id.into())),
        ("count".into(), fastnbt::Value::Int(1)),
    ]
    .into_iter()
    .collect()
}
fn bucket_bytes(s: &State) -> Option<Vec<u8>> {
    use fastnbt::Value;
    let mut n = stack(BUCKETS[s.size]);
    let stored = State {
        size: s.size,
        initialized: true,
        from_bucket: true,
        items: s.items.clone(),
        swallowed: s.swallowed.clone(),
        bucket_health: s.bucket_health,
        ..Default::default()
    };
    n.insert(
        "components".into(),
        Value::Compound(
            [(
                "minecraft:custom_data".into(),
                Value::Compound(
                    [(
                        "CatfishData".into(),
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
    let n: super::MobNbt = fastnbt::from_bytes(bytes).ok()?;
    let Value::Compound(c) = n.get("components")? else {
        return None;
    };
    let Value::Compound(d) = c.get("minecraft:custom_data")? else {
        return None;
    };
    let Value::String(s) = d.get("CatfishData")? else {
        return None;
    };
    serde_json::from_str(s).ok()
}
pub fn is_bucket(item: &str) -> bool {
    BUCKETS.contains(&item)
}
pub fn interact(click: &mut UseMob<'_>) -> UseResult {
    let (Some(e), Some(_), Ok(m), Some(bytes)) =
        (click.mob, click.player, mobs::require(), click.stack.read())
    else {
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
    let mut s = State::load(e);
    if id == "minecraft:sea_pickle" {
        spit(click.world, e, &mut s);
        s.save(e);
        return UseResult::Success;
    }
    if id != "minecraft:water_bucket" {
        return UseResult::Pass;
    }
    s.bucket_health = m.health(e).map(|(h, _)| h);
    if bucket_bytes(&s).is_none_or(|b| !click.give(&b)) {
        return UseResult::Fail;
    }
    if !click.creative {
        click.stack.shrink(1);
    }
    if let Some(v) = e.view() {
        sound(
            click.world,
            v.position,
            &s,
            "minecraft:item.bucket.fill_fish",
        );
    }
    e.discard();
    UseResult::Success
}
pub fn empty_bucket(click: &mut UseOnBlock<'_>) -> UseResult {
    let (Ok(m), Ok(es), Ok(c)) = (mobs::require(), entities::require(), content::require()) else {
        return UseResult::Fail;
    };
    let Some(size) = BUCKETS.iter().position(|id| *id == click.item) else {
        return UseResult::Pass;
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
    let clicked = click.position;
    let p = if water(click.world, clicked) {
        clicked
    } else {
        Pos {
            x: clicked.x + dx,
            y: clicked.y + dy,
            z: clicked.z + dz,
        }
    };
    if click.stack.count() == 0
        || !(water(click.world, p)
            || block(click.world, p).is_some_and(|b| {
                matches!(
                    b.as_str(),
                    "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
                )
            }))
    {
        return UseResult::Fail;
    }
    let mut before = [0];
    let Some(water) = c.state("minecraft:water[level=0]") else {
        return UseResult::Fail;
    };
    if !click.world.read(&[p], &mut before) {
        return UseResult::Fail;
    }
    let write = |state| {
        click.world.write(&[abi::BlockUpdate {
            position: p,
            state,
            flags: abi::UPDATE_ALL,
        }]) == 1
    };
    let changed = before[0] != water;
    if changed && !write(water) {
        return UseResult::Fail;
    }
    let Some(id) = m.spawn(click.world, KIND, center(p)) else {
        if changed {
            write(before[0]);
        }
        return UseResult::Fail;
    };
    let mut s = click
        .stack
        .read()
        .and_then(|b| bucket_state(&b))
        .unwrap_or_default();
    s.size = size;
    s.initialized = true;
    s.from_bucket = true;
    es.with_entity(click.world, id, |e| {
        apply_size(e, &s);
        s.bucket_health = None;
        s.save(e);
        m.make_persistent(e);
    });
    if !click.creative {
        if fastnbt::to_bytes(&stack("minecraft:bucket"))
            .ok()
            .is_none_or(|b| !click.give(&b))
        {
            es.with_entity(click.world, id, |e| e.discard());
            if changed {
                write(before[0]);
            }
            return UseResult::Fail;
        }
        click.stack.shrink(1);
    }
    sound(
        click.world,
        center(p),
        &s,
        "minecraft:item.bucket.empty_fish",
    );
    UseResult::Success
}
pub fn require() -> Result<(), InterfaceUnavailable> {
    mobs::require_storage()?;
    mobs::require()?.require_extension(mobs::MobsExtension::SpawnContext)?;
    mobs::require_health()?.require_attributes()?;
    mobs::require_loot()?.require_select_default()?;
    mobs::require_presentation()?;
    mobs::require_lifecycle()?;
    mob_ai::require_goal_control()?;
    effects::require()?.require_mob_sounds()?;
    effects::require()?.require_game_events()?;
    tags::require()?;
    stacks::require()?;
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
            carrier: "minecraft:cod",
            attributes: &[
                ("minecraft:max_health", 10.),
                ("minecraft:movement_speed", 0.25),
                ("minecraft:follow_range", 16.),
                ("minecraft:attack_damage", 2.),
            ],
        },
    )?;
    entities::require()
        .map_err(missing)?
        .mob_geometry(reg, KIND, [0.9, 0.6, 0.51], false, "")?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: BIOMES,
            category: SpawnCategory::WaterAmbient,
            weight: 4,
            min_count: 1,
            max_count: 3,
            location: SpawnLocation::InWater,
            carrier_rules: false,
        },
        super::spawn_rule,
    )?;
    m.on_spawn_context(reg, KIND, spawned)?;
    m.on_death(reg, KIND, death)?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, KIND)?;
    for (key, priority, controls) in [
        (WATER, 1, goal_control::MOVE),
        (FOOD, 3, goal_control::MOVE),
        (TEMPT, 4, goal_control::MOVE | goal_control::LOOK),
        (LANTERN, 5, goal_control::MOVE),
        (BOTTOM, 6, goal_control::MOVE),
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
    entities::require()
        .map_err(missing)?
        .on_damage_accepted(reg, KIND, super::hurt)?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        KIND,
        0,
        Some(super::pack5::lifecycle_tick),
        None,
    )?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "",
        "minecraft:entity.cod.hurt",
        "minecraft:entity.cod.death",
        "",
    )?;
    for (id, display_name) in BUCKETS.into_iter().zip([
        "Small Catfish Bucket",
        "Medium Catfish Bucket",
        "Large Catfish Bucket",
    ]) {
        items::require().map_err(missing)?.add_item(
            reg,
            &Item {
                id,
                display_name,
                carrier: "minecraft:cod_bucket",
                model: "minecraft:item/cod_bucket",
            },
        )?;
    }
    interaction::require()
        .map_err(missing)?
        .on_use_mob(reg, KIND, super::pack2::use_mob)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lantern_chill_ends_after_java_post_increment_boundary() {
        for roll in [0, 19] {
            let mut s = State::default();
            s.start_lantern_chill(roll);
            for _ in 0..=10 + roll {
                assert!(s.chill_at_lantern());
            }
            assert!(!s.chill_at_lantern());
        }
    }
    #[test]
    fn lantern_search_visits_positive_offsets_before_negative_ones() {
        assert_eq!(lantern_offsets(0).collect::<Vec<_>>(), vec![(0, 0)]);
        assert_eq!(
            lantern_offsets(1).collect::<Vec<_>>(),
            vec![
                (0, 1),
                (0, -1),
                (1, 0),
                (1, 1),
                (1, -1),
                (-1, 0),
                (-1, 1),
                (-1, -1)
            ]
        );
        assert_eq!(
            lantern_offsets(2).find(|&offset| matches!(offset, (1, -2) | (-1, 2))),
            Some((1, -2))
        );
        assert_eq!(lantern_offsets(2).count(), 16);
    }
    #[test]
    fn sizes_and_health_follow_spawn_rolls() {
        assert_eq!(choose_size(34, 10, true), 1);
        assert_eq!(choose_size(35, 10, true), 0);
        assert_eq!(choose_size(99, 9, true), 2);
        assert_eq!(choose_size(99, 9, false), 0);
        assert_eq!([health(0), health(1), health(2)], [10., 20., 30.]);
        assert_eq!(dimensions(2), [1.9, 0.9]);
    }
    #[test]
    fn storage_capacity_and_spit_timers() {
        let mut s = State::default();
        assert_eq!(s.capacity(), 3);
        s.items = vec![vec![1]; 3];
        assert!(s.full());
        s.size = 1;
        assert_eq!(s.capacity(), 9);
        assert!(!s.full());
        s.start_spit(59);
        assert_eq!((s.spit, s.eat_cooldown), (10, 119));
        for _ in 0..10 {
            s.timers();
        }
        assert_eq!((s.spit, s.eat_cooldown), (0, 109));
        s.size = 2;
        assert!(!s.full());
        s.swallowed = Some(Swallowed {
            kind: "alexsmobs:shoebill".into(),
            nbt: vec![1, 2],
        });
        assert!(s.full());
    }
    #[test]
    fn bucket_preserves_size_contents_and_health_without_runtime_targets() {
        let s = State {
            size: 2,
            initialized: true,
            swallowed: Some(Swallowed {
                kind: "alexsmobs:shoebill".into(),
                nbt: vec![1, 2],
            }),
            food: Some(42),
            bucket_health: Some(14.),
            ..Default::default()
        };
        let b = bucket_bytes(&s).unwrap();
        let restored = bucket_state(&b).unwrap();
        assert_eq!(restored.size, 2);
        assert!(restored.from_bucket);
        assert_eq!(restored.swallowed.unwrap().nbt, vec![1, 2]);
        assert_eq!(restored.bucket_health, Some(14.));
        assert_eq!(restored.food, None);
    }
}
