//! Alex's Mobs 1.22.9 platypus.
use super::random;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, Block, BlockMaterial, World},
    effects,
    entities::{self, Entity, EntityChange},
    interaction::{self, UseMob, UseOnBlock, UseResult},
    items::{self, Item},
    mob_ai::{self, native_goal_kind},
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    stacks, tags,
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:platypus";
pub const BUCKET: &str = "alexsmobs:platypus_bucket";
const FEDORA: &str = "alexsmobs:fedora";
pub(super) const EGG: &str = "alexsmobs:platypus_egg";
const CHARGE: &str = "alexsmobs:platypus_chargeables";
const SUPER: &str = "alexsmobs:platypus_super_chargeables";
const FOOD: &str = "alexsmobs:platypus_foodstuffs";
const BREED: &str = "alexsmobs:platypus_breedables";

#[derive(Serialize, Deserialize)]
struct State {
    sensing: bool,
    charged: bool,
    fedora: bool,
    egg: bool,
    swim: i32,
    dig_ticks: u32,
    drops: u32,
    cooldown: u32,
    target: Option<[i32; 3]>,
    courtship: u32,
}
impl Default for State {
    fn default() -> Self {
        Self {
            sensing: false,
            charged: false,
            fedora: false,
            egg: false,
            swim: -1000,
            dig_ticks: 0,
            drops: 2,
            cooldown: 0,
            target: None,
            courtship: 0,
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
        if let Ok(bytes) = serde_json::to_vec(self) {
            m.set_state(e, &bytes);
        }
    }
    fn enter(&self, hurt: bool) -> bool {
        !self.egg && (hurt || self.swim <= -1000 || self.sensing)
    }
    fn leave(&self) -> bool {
        self.egg || (self.swim > 600 && !self.sensing)
    }
    fn charge(&mut self, item: &str) -> bool {
        if self.sensing || !tag("item", CHARGE, item) {
            return false;
        }
        self.sensing = true;
        self.charged = tag("item", SUPER, item);
        true
    }
    fn clear_dig(&mut self) {
        self.sensing = false;
        self.charged = false;
        self.target = None;
        self.dig_ticks = 0;
        self.cooldown = 0;
    }
    fn dig(&mut self) -> bool {
        self.dig_ticks += 1;
        self.dig_ticks.is_multiple_of(100 / self.drops)
    }
}
fn tag(registry: &str, tag: &str, id: &str) -> bool {
    tags::require().is_ok_and(|t| t.contains(registry, tag, id))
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
fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum()
}
fn dig_motion(mut motion: [f64; 3]) -> [f64; 3] {
    motion[1] -= 0.01;
    motion
}
fn block(world: World<'_>, p: Pos) -> Option<String> {
    let mut state = [0];
    if !world.read(&[p], &mut state) {
        return None;
    }
    content::require().ok()?.describe_state(state[0])
}
fn block_tag(world: World<'_>, p: Pos, name: &str) -> bool {
    block(world, p).is_some_and(|b| tag("block", name, b.split('[').next().unwrap_or(&b)))
}
fn air(world: World<'_>, p: Pos) -> bool {
    block(world, p).is_some_and(|b| {
        matches!(
            b.as_str(),
            "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
        )
    })
}
fn water(world: World<'_>, p: Pos) -> bool {
    matches!(
        world.fluid_id(p).as_deref(),
        Some("minecraft:water" | "minecraft:flowing_water")
    )
}
fn habitat(world: World<'_>, p: Pos) -> bool {
    let below = Pos { y: p.y - 1, ..p };
    block_tag(world, below, "minecraft:sand")
        || block_tag(world, below, "alexsmobs:crocodile_spawns")
}
pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    let p = check.position;
    // shortcut: no dimension sea-level query; use the Overworld's sea level.
    p.y < 67 && block_tag(world, Pos { y: p.y - 1, ..p }, "alexsmobs:platypus_spawns")
}
fn valid_dig(world: World<'_>, p: Pos) -> bool {
    block_tag(world, p, "alexsmobs:platypus_digables") && water(world, Pos { y: p.y + 1, ..p })
}
fn seafloor(world: World<'_>, p: Pos) -> Option<Pos> {
    for _ in 0..15 {
        let mut q = Pos {
            x: p.x + random(15) as i32 - 7,
            z: p.z + random(15) as i32 - 7,
            ..p
        };
        while q.y > 1 && water(world, q) {
            q.y -= 1;
        }
        if valid_dig(world, q) {
            return Some(q);
        }
    }
    None
}
fn dig_site(world: World<'_>, p: Pos, wet: bool) -> Option<Pos> {
    if wet {
        return seafloor(world, p);
    }
    for _ in 0..15 {
        let mut q = Pos {
            x: p.x + random(15) as i32 - 7,
            y: p.y + 3,
            z: p.z + random(15) as i32 - 7,
        };
        while q.y > 1 && air(world, q) {
            q.y -= 1;
        }
        if water(world, q)
            && let Some(site) = seafloor(world, q)
        {
            return Some(site);
        }
    }
    None
}
fn seek(p: Pos, radius: i32, predicate: impl Fn(Pos) -> bool) -> Option<Pos> {
    for _ in 0..15 {
        let x = p.x + random((radius * 2 + 1) as u64) as i32 - radius;
        let z = p.z + random((radius * 2 + 1) as u64) as i32 - radius;
        for y in (p.y - 4..=p.y + 3).rev() {
            let q = Pos { x, y, z };
            if predicate(q) {
                return Some(q);
            }
        }
    }
    None
}
fn reward(charged: bool, roll: u64, clay_count: u64) -> (&'static str, i32) {
    match (charged, roll) {
        (true, 0..=19) => ("minecraft:clay_ball", 1 + (clay_count % 2) as i32),
        (false, 0..=19) => ("minecraft:clay_ball", 1),
        (true, 30) => (FEDORA, 1),
        _ => ("alexsmobs:maggot", 1),
    }
}
fn stack(id: &str, count: i32) -> super::MobNbt {
    use fastnbt::Value;
    [
        ("id".into(), Value::String(id.into())),
        ("count".into(), Value::Int(count)),
    ]
    .into_iter()
    .collect()
}
fn item_id(bytes: &[u8]) -> Option<String> {
    match fastnbt::from_bytes::<super::MobNbt>(bytes)
        .ok()?
        .remove("id")?
    {
        fastnbt::Value::String(id) => Some(id),
        _ => None,
    }
}
fn drop_item(world: World<'_>, at: [f64; 3], id: &str, count: i32) {
    if let (Ok(s), Ok(b)) = (stacks::require(), fastnbt::to_bytes(&stack(id, count))) {
        s.spawn(world, at, [0., 0.04, 0.], &b);
    }
}
fn sound(world: World<'_>, at: [f64; 3], id: &str, volume: f32, pitch: f32) {
    if let Ok(fx) = effects::require() {
        fx.play_sound(world, at, id, 5, volume, pitch);
    }
}
fn nearest(
    world: World<'_>,
    e: Entity<'_>,
    radius: f64,
    pred: impl Fn(Entity<'_>) -> bool,
) -> Option<(i32, [f64; 3])> {
    let api = entities::require().ok()?;
    let at = e.view()?.position;
    api.entities_in(
        world,
        at.map(|x| x - radius),
        at.map(|x| x + radius),
        e.id(),
    )
    .into_iter()
    .filter_map(|id| {
        api.with_entity(world, id, |other| {
            let p = other.view()?.position;
            (distance(at, p) <= radius * radius && pred(other)).then_some((id, p))
        })
        .flatten()
    })
    .min_by(|a, b| distance(at, a.1).total_cmp(&distance(at, b.1)))
}
pub(super) fn tick(world: World<'_>, e: Entity<'_>) {
    let (Ok(m), Ok(ai), Ok(es), Some(v)) = (
        mobs::require(),
        mob_ai::require(),
        entities::require(),
        e.view(),
    ) else {
        return;
    };
    let mut s = State::load(m, e);
    let p = pos(v.position);
    let wet = water(world, p);
    let hurt = ai.last_hurt_by(e).is_some();
    let now = e.age().unwrap_or_default();
    if now == 1
        && let Ok(g) = mob_ai::require_goal_control()
    {
        g.add(e, native_goal_kind::LOOK_AROUND, 8, 1., "");
        g.add(
            e,
            native_goal_kind::LOOK_AT_ENTITY,
            9,
            6.,
            "minecraft:player",
        );
    }
    if !wet {
        e.set_air_supply(4800);
    }
    s.swim = if wet {
        s.swim.saturating_add(1)
    } else {
        s.swim.saturating_sub(1)
    };
    m.set_no_gravity(e, wet);
    if s.sensing && hurt {
        s.clear_dig();
    }
    if s.egg {
        if now % 20 == 0
            && let Some(site) = seek(p, 16, |q| air(world, q) && habitat(world, q))
        {
            if !wet && distance(v.position, center(site)) < 1.3_f64.powi(2) {
                if let Ok(c) = content::require()
                    && let (Some(air), Some(egg)) = (
                        c.state("minecraft:air"),
                        c.state(&format!("{EGG}[eggs={},hatch=0]", 1 + random(3))),
                    )
                    && super::replace_block(world, site, air, egg)
                {
                    s.egg = false;
                    m.set_love_ticks(e, 600);
                    sound(
                        world,
                        v.position,
                        "minecraft:entity.turtle.lay_egg",
                        0.3,
                        0.9 + random(200) as f32 / 1000.,
                    );
                }
            } else {
                ai.walk_to(e, center(site), 1.);
            }
        }
    } else if m.is_in_love(e) == Some(true) && m.age(e) == Some(0) {
        if let Some((id, at)) = nearest(world, e, 8., |other| {
            m.kind(other) == Some(KIND)
                && m.is_in_love(other) == Some(true)
                && m.age(other) == Some(0)
                && !State::load(m, other).egg
        }) {
            ai.walk_to(e, at, 1.);
            ai.look_at(e, at);
            s.courtship = if distance(v.position, at) < 9. {
                s.courtship + 1
            } else {
                0
            };
            if s.courtship >= 60 {
                es.with_entity(world, id, |other| {
                    if m.is_in_love(other) == Some(true) {
                        m.set_love_ticks(other, 0);
                        m.set_age(other, 6000);
                        m.set_love_ticks(e, 0);
                        m.set_age(e, 6000);
                        s.egg = true;
                        m.award_experience(world, v.position, 1 + random(7) as u32);
                    }
                });
                s.courtship = 0;
            }
        } else {
            s.courtship = 0;
        }
    } else if s.sensing {
        if let Some([x, y, z]) = s.target {
            let site = Pos { x, y, z };
            if !valid_dig(world, site) {
                s.clear_dig();
            } else {
                let at = [x as f64 + 0.5, y as f64 + 1.5, z as f64 + 0.5];
                if distance(v.position, at) < 2. {
                    ai.stop(e);
                    e.change(&EntityChange {
                        mask: entities::SET_MOTION,
                        motion: dig_motion(v.motion),
                        ..Default::default()
                    });
                    let drop = s.dig();
                    if s.dig_ticks.is_multiple_of(5) {
                        sound(
                            world,
                            v.position,
                            "minecraft:block.gravel.hit",
                            1.,
                            0.5 + random(500) as f32 / 1000.,
                        );
                    }
                    if drop {
                        let (item, count) = reward(
                            s.charged,
                            random(if s.charged { 31 } else { 27 }),
                            random(2),
                        );
                        drop_item(world, v.position, item, count);
                    }
                    if s.dig_ticks >= 100 {
                        s.clear_dig();
                    }
                } else {
                    ai.walk_to(e, center(Pos { y: y + 1, ..site }), 1.);
                    ai.look_at(e, at);
                }
            }
        } else if s.cooldown == 0 {
            s.cooldown = 20 + random(20) as u32;
            s.drops = 2 + random(5) as u32;
            s.target = dig_site(world, p, wet).map(|q| [q.x, q.y, q.z]);
        } else {
            s.cooldown -= 1;
        }
        if let Ok(fx) = effects::require() {
            fx.particles(
                world,
                "minecraft:happy_villager",
                v.position,
                [0.3, 0.1, 0.3],
                0.,
                2,
            );
        }
    } else if now % 20 == 0 {
        if !wet && s.enter(hurt) {
            if let Some(q) = seek(p, 10, |q| water(world, q)) {
                ai.walk_to(e, center(q), 1.);
            }
        } else if wet && s.leave() {
            if let Some(q) = seek(p, 10, |q| {
                air(world, q) && world.block_solid(Pos { y: q.y - 1, ..q }) == Some(true)
            }) {
                ai.walk_to(e, center(q), 1.);
            }
        } else if let Ok(st) = stacks::require()
            && let Some((id, at)) = nearest(world, e, 15., |other| {
                st.entity_stack(other)
                    .and_then(|b| item_id(&b))
                    .is_some_and(|id| tag("item", FOOD, &id))
            })
        {
            ai.walk_to(e, at, 1.);
            if distance(v.position, at) < 2. {
                es.with_entity(world, id, |other| {
                    if let Some(bytes) = st.entity_stack(other)
                        && let Some(item) = item_id(&bytes)
                        && st.take_one(other, &bytes).is_some()
                    {
                        s.charge(&item);
                        sound(world, v.position, "minecraft:entity.cat.eat", 1., 1.);
                    }
                });
            }
        } else if let Some((_, at)) = nearest(world, e, 10., |other| {
            other
                .player_selected_slot()
                .and_then(|slot| other.player_inventory_item(slot))
                .is_some_and(|id| tag("item", FOOD, &id))
        }) {
            ai.walk_to(e, at, 1.);
            ai.look_at(e, at);
        } else if random(if wet { 30 } else { 60 }) == 0
            && let Some(q) = seek(p, 10, |q| {
                if wet {
                    water(world, q)
                } else {
                    air(world, q) && world.block_solid(Pos { y: q.y - 1, ..q }) == Some(true)
                }
            })
        {
            ai.walk_to(e, center(q), 1.);
        }
    }
    s.save(m, e);
}
pub(super) fn poison(world: World<'_>, e: Entity<'_>) {
    let (Ok(ai), Ok(es)) = (mob_ai::require(), entities::require()) else {
        return;
    };
    if let Some((_, direct)) = ai.damage_source() {
        es.with_entity(world, direct, |other| {
            if other
                .view()
                .is_some_and(|v| v.kind & (entities::ENTITY_LIVING | entities::ENTITY_PLAYER) != 0)
            {
                other.add_effect("minecraft:poison", 100, 0, false, true);
            }
        });
    }
    if let Ok(m) = mobs::require() {
        let mut s = State::load(m, e);
        if s.sensing {
            s.clear_dig();
            s.save(m, e);
        }
    }
}
fn bucket_stack(s: &State) -> Option<Vec<u8>> {
    use fastnbt::Value;
    let mut b = stack(BUCKET, 1);
    let saved = serde_json::to_string(s).ok()?;
    b.insert(
        "components".into(),
        Value::Compound(
            [(
                "minecraft:custom_data".into(),
                Value::Compound(
                    [("PlatypusData".into(), Value::String(saved))]
                        .into_iter()
                        .collect(),
                ),
            )]
            .into_iter()
            .collect(),
        ),
    );
    fastnbt::to_bytes(&b).ok()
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
    let Value::String(s) = d.get("PlatypusData")? else {
        return None;
    };
    serde_json::from_str(s).ok()
}
pub(super) fn interact(click: &mut UseMob<'_>) -> UseResult {
    let (Some(e), Ok(m)) = (click.mob, mobs::require()) else {
        return UseResult::Pass;
    };
    let Some(item) = click.stack.read().and_then(|b| item_id(&b)) else {
        return UseResult::Pass;
    };
    if click.stack.count() == 0 {
        return UseResult::Pass;
    }
    let mut s = State::load(m, e);
    if item == FEDORA && !s.fedora {
        s.fedora = true;
    } else if s.charge(&item) {
    } else if item == "minecraft:water_bucket" {
        if bucket_stack(&s).is_none_or(|b| !click.give(&b)) {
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
        return UseResult::Success;
    } else if tag("item", BREED, &item) {
        let fed = match m.age(e) {
            Some(age) if age < 0 => m.set_age(e, (age + (-age / 20 / 10) * 20).min(0)),
            Some(0) if m.is_in_love(e) == Some(false) => m.set_love_ticks(e, 600),
            _ => false,
        };
        if !fed {
            return UseResult::Consume;
        }
    } else {
        return UseResult::Consume;
    }
    if !click.creative {
        click.stack.shrink(1);
    }
    s.save(m, e);
    UseResult::Success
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
    .get(click.face as usize) else {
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
    if !click.world.read(&[p], &mut before)
        || !super::replace_block(click.world, p, before[0], water)
    {
        return UseResult::Fail;
    }
    let Some(id) = m.spawn(click.world, KIND, center(p)) else {
        super::replace_block(click.world, p, water, before[0]);
        return UseResult::Fail;
    };
    es.with_entity(click.world, id, |e| {
        m.make_persistent(e);
        let s = click
            .stack
            .read()
            .and_then(|b| bucket_state(&b))
            .unwrap_or_default();
        s.save(m, e);
    });
    if !click.creative {
        if fastnbt::to_bytes(&stack("minecraft:bucket", 1))
            .ok()
            .is_none_or(|b| !click.give(&b))
        {
            es.with_entity(click.world, id, |e| e.discard());
            super::replace_block(click.world, p, water, before[0]);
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
fn death(world: World<'_>, e: Entity<'_>) {
    if let Ok(l) = mobs::require_loot() {
        l.suppress(e);
    }
    if let (Ok(m), Some(v)) = (mobs::require(), e.view())
        && State::load(m, e).fedora
    {
        drop_item(world, v.position, FEDORA, 1);
    }
}
pub(super) fn hatch(world: World<'_>, p: Pos, state: u32) {
    if !habitat(world, p) || random(15) != 0 {
        return;
    }
    let (Ok(c), Ok(m), Ok(es)) = (content::require(), mobs::require(), entities::require()) else {
        return;
    };
    let Some(desc) = c.describe_state(state) else {
        return;
    };
    let Some(props) = desc
        .strip_prefix("alexsmobs:platypus_egg[")
        .and_then(|s| s.strip_suffix(']'))
    else {
        return;
    };
    let get = |key: &str| {
        props.split(',').find_map(|s| {
            s.split_once('=')
                .filter(|(k, _)| *k == key)
                .and_then(|(_, v)| v.parse::<u32>().ok())
        })
    };
    let (Some(eggs), Some(stage)) = (get("eggs"), get("hatch")) else {
        return;
    };
    if stage < 2 {
        if let Some(next) = c.state(&format!("{EGG}[eggs={eggs},hatch={}]", stage + 1))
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
    } else if let Some(air) = c.state("minecraft:air")
        && super::replace_block(world, p, state, air)
    {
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
                es.with_entity(world, id, |baby| m.set_age(baby, -24000));
            }
        }
    }
}
fn register_egg(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let c = content::require().map_err(|_| RegistrationError::InvalidDefinition)?;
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
            display_name: "Platypus Egg",
            entity: "",
            item_model: "minecraft:item/turtle_egg",
            states: &states,
        },
        None,
    )?;
    c.set_block_material(
        reg,
        EGG,
        &BlockMaterial {
            template: "minecraft:iron_block",
            hardness: Some(0.5),
            map_color: Some("sand"),
        },
    )
}
pub fn require() -> Result<(), InterfaceUnavailable> {
    mobs::require_loot()?;
    effects::require()?.require_mob_sounds()?;
    content::require()?.require_random_tick()?;
    stacks::require()?.require_pickup()?;
    Ok(())
}
pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let m = mobs::require().map_err(missing)?;
    m.add_mob(
        reg,
        &Mob {
            id: KIND,
            carrier: "minecraft:axolotl",
            attributes: &[
                ("minecraft:max_health", 10.),
                ("minecraft:follow_range", 16.),
                ("minecraft:movement_speed", 0.2_f32 as f64),
            ],
        },
    )?;
    entities::require()
        .map_err(missing)?
        .mob_geometry(reg, KIND, [0.8, 0.5, 0.425], false, "")?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: "minecraft:river|biomesoplenty:tundra_bog|terralith:warm_river",
            category: SpawnCategory::Creature,
            weight: 20,
            min_count: 1,
            max_count: 2,
            location: SpawnLocation::OnGround,
            carrier_rules: false,
        },
        super::spawn_rule,
    )?;
    mob_ai::require()
        .map_err(missing)?
        .replace_goals(reg, KIND)?;
    m.on_death(reg, KIND, death)?;
    entities::require()
        .map_err(missing)?
        .on_damage_accepted(reg, KIND, super::hurt)?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "alexsmobs:platypus_idle",
        "alexsmobs:platypus_hurt",
        "alexsmobs:platypus_hurt",
        "",
    )?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        KIND,
        0,
        Some(super::pack5::lifecycle_tick),
        None,
    )?;
    let items = items::require().map_err(missing)?;
    for (id, name, carrier, model) in [
        (
            BUCKET,
            "Bucket of Platypus",
            "minecraft:water_bucket",
            "minecraft:item/water_bucket",
        ),
        (
            FEDORA,
            "Fedora",
            "minecraft:leather_helmet",
            "minecraft:item/leather_helmet",
        ),
    ] {
        items.add_item(
            reg,
            &Item {
                id,
                display_name: name,
                carrier,
                model,
            },
        )?;
    }
    interaction::require()
        .map_err(missing)?
        .on_use_mob(reg, KIND, super::pack2::use_mob)?;
    register_egg(reg)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn digging_adds_downward_motion_without_erasing_water_drift() {
        let motion = dig_motion([0.2, 0., -0.3]);
        assert_eq!(motion, [0.2, -0.01, -0.3]);
    }
    #[test]
    fn dig_intervals_and_rewards() {
        for n in 2..=6 {
            let mut s = State {
                drops: n,
                ..Default::default()
            };
            assert_eq!((0..100).filter(|_| s.dig()).count(), n as usize);
        }
        assert_eq!(
            (0..27)
                .filter(|&r| reward(false, r, 0).0 == "minecraft:clay_ball")
                .count(),
            20
        );
        assert_eq!(reward(true, 30, 0), (FEDORA, 1));
        assert_eq!(reward(true, 0, 1), ("minecraft:clay_ball", 2));
    }
    #[test]
    fn water_and_bucket_state() {
        let mut s = State::default();
        assert!(s.enter(false));
        s.swim = 600;
        assert!(!s.leave());
        s.swim += 1;
        assert!(s.leave());
        s.sensing = true;
        assert!(!s.leave());
        s.egg = true;
        assert!(s.leave());
        assert!(!s.enter(true));
        s.fedora = true;
        let restored = bucket_state(&bucket_stack(&s).unwrap()).unwrap();
        assert!(restored.fedora && restored.egg && restored.sensing);
    }
}
