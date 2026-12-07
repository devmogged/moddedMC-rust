//! Mungus from Alex's Mobs 1.22.9.
use super::{pack2_items as items, random};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, World},
    effects,
    entities::{self, Entity},
    interaction::{self, UseMob, UseResult},
    mob_ai::{self, Goal, goal_control, goal_phase},
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    stacks, tags,
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:mungus";
pub const TEMPT: u64 = 63031;
pub const BEAM: u64 = 63032;
pub const ITEMS: u64 = 63033;
const SPORES: &str = "alexsmobs:mungal_spores";
const MUSHROOMS: [&str; 4] = [
    "minecraft:brown_mushroom",
    "minecraft:red_mushroom",
    "minecraft:crimson_fungus",
    "minecraft:warped_fungus",
];

#[derive(Debug, Serialize, Deserialize)]
struct State {
    mushroom: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    custom_mushroom: Option<String>,
    count: u8,
    egg_time: u32,
    beam: i32,
    delay: u32,
    target: Option<[i32; 3]>,
    reverting: u8,
    alt: bool,
    #[serde(default)]
    explosion_disabled: bool,
}
impl Default for State {
    fn default() -> Self {
        Self {
            mushroom: Some(random(2) as u8),
            custom_mushroom: None,
            count: random(2) as u8,
            egg_time: egg_time(),
            beam: 0,
            delay: 70,
            target: None,
            reverting: 0,
            alt: random(2) == 0,
            explosion_disabled: false,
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
    fn mushroom_name(&self) -> Option<&str> {
        self.custom_mushroom
            .as_deref()
            .or_else(|| MUSHROOMS.get(usize::from(self.mushroom?)).copied())
    }
    fn follows(&self, item: &str) -> bool {
        self.count == 0 || self.mushroom_name() == Some(item)
    }
    fn feed(&mut self, item: &str) -> bool {
        if self.count >= 5 || !self.follows(item) {
            return false;
        }
        self.mushroom = mushroom(item);
        self.custom_mushroom = self.mushroom.is_none().then(|| item.to_owned());
        self.count += 1;
        true
    }
    fn interrupt(&mut self) {
        self.target = None;
        self.beam = self.beam.min(-1200);
    }
    fn shear(&mut self) -> bool {
        if self.count == 0 || self.mushroom_name().is_none() {
            return false;
        }
        self.count -= 1;
        if self.count == 0 {
            self.mushroom = None;
            self.custom_mushroom = None;
            self.interrupt();
        }
        true
    }
    fn egg_due(&mut self, adult: bool) -> bool {
        if !adult {
            return false;
        }
        self.egg_time = self.egg_time.saturating_sub(1);
        self.egg_time == 0
    }
    fn advance_beam(&mut self) -> bool {
        self.beam += 1;
        self.beam > 200
    }
    fn finish_beam(&mut self) {
        self.count = self.count.saturating_sub(1);
        self.interrupt();
    }
}
fn egg_time() -> u32 {
    24000 + random(24000) as u32
}
fn mushroom(item: &str) -> Option<u8> {
    MUSHROOMS.iter().position(|s| *s == item).map(|i| i as u8)
}
fn is_food(item: &str) -> bool {
    super::config::mungus_terrain(item).is_some()
        && content::require().is_ok_and(|blocks| blocks.state(item).is_some())
}
fn replacement_tag(ground: &str) -> &'static str {
    match ground {
        "minecraft:crimson_nylium" | "minecraft:warped_nylium" => "alexsmobs:mungus_replace_nether",
        _ => "alexsmobs:mungus_replace_mushroom",
    }
}

// Java's reversion samples quart Y starting at the truncated entity Y,
// rather than the bottom of the selected section.
fn restoration_quarts(p: Pos) -> [Pos; 64] {
    std::array::from_fn(|i| Pos {
        x: p.x.div_euclid(16) * 4 + (i % 4) as i32,
        y: p.y.div_euclid(4) + (i / 16) as i32,
        z: p.z.div_euclid(16) * 4 + (i / 4 % 4) as i32,
    })
}

fn transform_biome(world: World<'_>, p: Pos, biome: &str, reverting: bool) {
    if reverting {
        let Some(ids) = moddedmc_api::worldgen_lookup::require()
            .ok()
            .and_then(|lookup| lookup.noise_biomes(world, &restoration_quarts(p)))
        else {
            return;
        };
        if ids.len() == 64 {
            let names = std::array::from_fn(|i| ids[i].as_str());
            world.set_biome_section(p, &names);
        }
    } else {
        world.set_biome_section(p, &[biome; 64]);
    }
}
fn pos(p: [f64; 3]) -> Pos {
    Pos {
        x: p[0].floor() as i32,
        y: p[1].floor() as i32,
        z: p[2].floor() as i32,
    }
}
fn offset(p: Pos, x: i32, y: i32, z: i32) -> Pos {
    Pos {
        x: p.x + x,
        y: p.y + y,
        z: p.z + z,
    }
}
fn center(p: Pos) -> [f64; 3] {
    [p.x as f64 + 0.5, p.y as f64 + 0.5, p.z as f64 + 0.5]
}
fn read(world: World<'_>, p: Pos) -> Option<u32> {
    let mut s = [0];
    world.read(&[p], &mut s).then_some(s[0])
}
fn set(world: World<'_>, p: Pos, state: u32) -> bool {
    world.write(&[abi::BlockUpdate {
        position: p,
        state,
        flags: abi::UPDATE_ALL,
    }]) == 1
}
fn adult(mob: Entity<'_>) -> bool {
    mobs::require()
        .ok()
        .and_then(|m| m.age(mob))
        .is_some_and(|a| a >= 0)
}
fn sound(world: World<'_>, mob: Entity<'_>, id: &str) {
    super::desert::mob_sound(world, mob, id, 1.);
}
fn event(world: World<'_>, mob: Entity<'_>, id: &str) {
    if let (Ok(e), Some(v)) = (effects::require(), mob.view()) {
        e.emit_game_event(world, id, v.position, Some(mob.id()));
    }
}
fn plant_sound(world: World<'_>, mob: Entity<'_>) {
    sound(world, mob, "minecraft:block.fungus.place");
    event(world, mob, "minecraft:block_place");
}
fn spawn_spore(world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(stacks), Some(v)) = (stacks::require(), mob.view()) else {
        return false;
    };
    let Ok(bytes) = fastnbt::to_bytes(&super::MobNbt::from([
        ("id".into(), fastnbt::Value::String(SPORES.into())),
        ("count".into(), fastnbt::Value::Int(1)),
    ])) else {
        return false;
    };
    stacks.spawn(world, v.position, [0.; 3], &bytes).is_some()
}
fn visible(world: World<'_>, mob: Entity<'_>, p: Pos) -> bool {
    let Some(v) = mob.view() else {
        return false;
    };
    let mut from = v.position;
    from[1] += mob.eye_height().unwrap_or(1.);
    world
        .raycast(from, center(p), Some(mob.id()))
        .is_some_and(|(block, entity)| entity.is_none() && (block.is_none() || block == Some(p)))
}
fn mushroom_state(s: &State) -> Option<u32> {
    content::require().ok()?.state(s.mushroom_name()?)
}
fn grow(world: World<'_>, p: Pos, state: u32) -> bool {
    world.bonemeal(p, state);
    if read(world, p).is_some_and(|v| v != state) {
        return true;
    }
    let Some(air) = content::require()
        .ok()
        .and_then(|c| c.state("minecraft:air"))
    else {
        return false;
    };
    let mut grown = 0;
    let max = 2 + random(3);
    for _ in 0..15 {
        if grown >= max {
            break;
        }
        let q = offset(
            p,
            random(10) as i32 - 5,
            random(4) as i32 - 2,
            random(10) as i32 - 5,
        );
        if read(world, q) == Some(air)
            && world.block_solid(offset(q, 0, -1, 0)) == Some(true)
            && set(world, q, state)
        {
            grown += 1;
        }
    }
    false
}
fn spread(world: World<'_>, mob: Entity<'_>, s: &State, reverting: bool, mode: u8) {
    let (Some(v), Ok(c), Ok(tags)) = (mob.view(), content::require(), tags::require()) else {
        return;
    };
    event(world, mob, "minecraft:explode");
    sound(world, mob, "minecraft:entity.generic.explode");
    if let Ok(e) = effects::require() {
        e.particles(
            world,
            "minecraft:explosion",
            v.position,
            [3., 1., 3.],
            0.,
            5,
        );
    }
    let target = s.mushroom_name().and_then(super::config::mungus_terrain);
    let (biome, ground) = target.as_ref().map_or(
        ("minecraft:mushroom_fields", "minecraft:mycelium"),
        |(biome, ground)| (biome.as_str(), ground.as_str()),
    );
    if mode == 2 {
        let mut p = pos(v.position);
        p.y = v.position[1] as i32;
        transform_biome(world, p, biome, reverting);
    }
    if reverting {
        return;
    }
    let Some(shroom) = mushroom_state(s) else {
        return;
    };
    let Some((ground, tag)) = c
        .state(ground)
        .map(|state| (state, replacement_tag(ground)))
        .or_else(|| {
            c.state("minecraft:mycelium")
                .map(|state| (state, replacement_tag("minecraft:mycelium")))
        })
    else {
        return;
    };
    let p = pos(v.position);
    let radius = (9.0_f32 * 0.333 + 0.5).powi(2);
    for x in -3..=3 {
        for y in -3..=3 {
            for z in -3..=3 {
                let dist = (x * x + y * y + z * z) as f32;
                if dist > radius || random(1 << 24) as f32 / (1 << 24) as f32 <= dist / radius {
                    continue;
                }
                let q = offset(p, x, y, z);
                let above = offset(q, 0, 1, 0);
                if world.block_solid(above) != Some(false) {
                    continue;
                }
                if read(world, q)
                    .and_then(|s| c.describe_state(s))
                    .is_some_and(|s| tags.contains("block", tag, s.split('[').next().unwrap_or(&s)))
                {
                    set(world, q, ground);
                }
                if random(4) == 0
                    && world.block_solid(q) == Some(true)
                    && world.fluid_id(above).as_deref() == Some("minecraft:empty")
                {
                    set(world, above, shroom);
                }
            }
        }
    }
}
pub(super) fn tick(world: World<'_>, mob: Entity<'_>) {
    let mut s = State::load(mob);
    if mob.age() == Some(1)
        && let Ok(goals) = mob_ai::require_goal_control()
    {
        use mob_ai::native_goal_kind as n;
        for (kind, priority, speed, target) in [
            (n::SWIM, 1, 1., ""),
            (n::ESCAPE_DANGER, 2, 1.25, ""),
            (n::FOLLOW_PARENT, 6, 1.1, ""),
            (n::WANDER, 7, 1., ""),
            (n::LOOK_AT_ENTITY, 8, 15., "minecraft:player"),
            (n::LOOK_AROUND, 8, 1., ""),
        ] {
            goals.add(mob, kind, priority, speed, target);
        }
    }
    if s.egg_due(adult(mob)) && spawn_spore(world, mob) {
        s.egg_time = egg_time();
    }
    if s.beam < 0 {
        s.beam += 1;
    }
    advance_reversion(
        world,
        mob,
        &mut s,
        super::config::mungus_biome_transformation_type(),
        1,
    );
    s.save(mob);
}
pub(super) fn mosco_ready(mob: Entity<'_>) -> bool {
    let s = State::load(mob);
    s.mushroom == Some(3) && s.count >= 5
}

pub(super) fn disable_explosion(mob: Entity<'_>) {
    let mut s = State::load(mob);
    s.explosion_disabled = true;
    s.save(mob);
}

fn death_tick(world: World<'_>, mob: Entity<'_>, tick: u8) {
    let mut s = State::load(mob);
    let mode = super::config::mungus_biome_transformation_type();
    let adult = adult(mob);
    let eligible = death_spread_eligible(&s, adult, mode);
    if death_spread_due(&s, adult, tick, mode) {
        spread(world, mob, &s, s.reverting > 0, mode);
    }
    if s.reverting > 0 && mode == 2 {
        advance_reversion(world, mob, &mut s, mode, if eligible { 3 } else { 1 });
        s.save(mob);
    }
}
fn death_spread_eligible(s: &State, adult: bool, mode: u8) -> bool {
    mode > 0 && !s.explosion_disabled && s.count >= 5 && adult
}
fn death_spread_due(s: &State, adult: bool, tick: u8, mode: u8) -> bool {
    tick == 19 && death_spread_eligible(s, adult, mode)
}
fn advance_reversion(world: World<'_>, mob: Entity<'_>, s: &mut State, mode: u8, step: u8) {
    if mode == 2 && s.reverting > 0 {
        s.reverting = s.reverting.saturating_sub(step);
        if s.reverting == 0 {
            spread(world, mob, s, true, mode);
        }
    }
}
pub(super) fn hurt(world: World<'_>, mob: Entity<'_>, final_damage: f32) {
    if final_damage <= 0. {
        return;
    }
    let mut s = State::load(mob);
    s.interrupt();
    s.save(mob);
    let (Ok(ai), Ok(es), Ok(m), Some(v)) = (
        mob_ai::require(),
        entities::require(),
        mobs::require(),
        mob.view(),
    ) else {
        return;
    };
    if let Some((id, _)) = ai.last_hurt_by(mob) {
        if es
            .with_entity(world, id, |e| m.kind(e) == Some("alexsmobs:bunfungus"))
            .unwrap_or(true)
        {
            return;
        }
        for e in es.entities_in(
            world,
            [
                v.position[0] - 16.,
                v.position[1] - 10.,
                v.position[2] - 16.,
            ],
            [
                v.position[0] + 16.,
                v.position[1] + 10.,
                v.position[2] + 16.,
            ],
            mob.id(),
        ) {
            es.with_entity(world, e, |other| {
                if m.kind(other) == Some(super::bunfungus::KIND)
                    && ai.target(other).is_none()
                    && es
                        .with_entity(world, id, |attacker| {
                            super::bunfungus::defends(other, attacker)
                        })
                        .unwrap_or(false)
                {
                    ai.set_target(world, other, Some(id));
                }
            });
        }
    }
}
pub(super) fn interact(click: &mut UseMob<'_>) -> UseResult {
    let (Some(mob), Some(player), Ok(m), Some(raw)) =
        (click.mob, click.player, mobs::require(), click.stack.read())
    else {
        return UseResult::Pass;
    };
    let Some(item) = items::item(&raw) else {
        return UseResult::Pass;
    };
    if items::tagged("alexsmobs:mungus_breedables", &item) {
        return if m.feed_breeding(mob, player, &mut click.stack) {
            UseResult::Success
        } else {
            UseResult::Fail
        };
    }
    let mut s = State::load(mob);
    if item == "minecraft:shears" {
        if !s.shear() {
            return UseResult::Consume;
        }
        if !s.save(mob) {
            return UseResult::Fail;
        }
        if !click.creative
            && let Ok(stacks) = stacks::require()
            && let Some(worn) = stacks.damage(&raw, 1)
        {
            if worn.is_empty() {
                click.stack.shrink(1);
            } else {
                click.stack.write(&worn);
            }
        }
        sound(click.world, mob, "minecraft:entity.sheep.shear");
        event(click.world, mob, "minecraft:entity_interact");
        return UseResult::Success;
    }
    if item == "minecraft:poisonous_potato" && adult(mob) {
        if s.reverting == 0 {
            s.reverting = 20;
        }
    } else if is_food(&item) && s.feed(&item) {
        s.reverting = 0;
        plant_sound(click.world, mob);
    } else {
        return UseResult::Consume;
    }
    if !s.save(mob) {
        return UseResult::Fail;
    }
    if !click.creative {
        click.stack.shrink(1);
    }
    UseResult::Success
}
fn search_ring(radius: i32) -> impl Iterator<Item = (i32, i32)> {
    let axis = move || std::iter::once(0).chain((1..=radius).flat_map(|i| [i, -i]));
    axis().flat_map(move |x| {
        axis()
            .filter(move |z| x.abs().max(z.abs()) == radius)
            .map(move |z| (x, z))
    })
}
fn search(world: World<'_>, origin: Pos, state: u32) -> Option<[i32; 3]> {
    for y in -6..=4 {
        for r in 0_i32..20 {
            for (x, z) in search_ring(r) {
                let p = offset(origin, x, y, z);
                if read(world, p) == Some(state) {
                    return Some([p.x, p.y, p.z]);
                }
            }
        }
    }
    None
}
pub fn owns(key: u64) -> bool {
    matches!(key, TEMPT | BEAM | ITEMS)
}
pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(ai), Some(v)) = (mob_ai::require(), mob.view()) else {
        return false;
    };
    let mut s = State::load(mob);
    if phase == goal_phase::STOP {
        if key == BEAM {
            s.target = None;
            s.save(mob);
        }
        ai.stop(mob);
        return false;
    }
    match key {
        TEMPT => {
            let near = items::nearest(world, mob, 10., |p| {
                p.registry_id() == "minecraft:player"
                    && mobs::require().is_ok_and(|m| m.game_mode(p) != Some(3))
            });
            let near = near.filter(|(id, _)| {
                entities::require().is_ok_and(|es| {
                    es.with_entity(world, *id, |p| {
                        [p.player_selected_slot(), Some(40)]
                            .into_iter()
                            .flatten()
                            .any(|slot| {
                                p.player_inventory_item(slot).is_some_and(|item| {
                                    item == SPORES || (is_food(&item) && s.follows(&item))
                                })
                            })
                    })
                    .unwrap_or(false)
                })
            });
            match phase {
                goal_phase::CAN_START | goal_phase::CONTINUE => near.is_some(),
                goal_phase::TICK => {
                    if let Some((_, at)) = near {
                        ai.look_at(mob, at);
                        if items::distance(v.position, at) < 2.5 {
                            ai.stop(mob);
                        } else {
                            ai.walk_to(mob, at, 1.);
                        }
                    }
                    false
                }
                _ => false,
            }
        }
        ITEMS => {
            let (Ok(stacks), Ok(es)) = (stacks::require(), entities::require()) else {
                return false;
            };
            if s.count >= 5 {
                return false;
            }
            let near = items::nearest(world, mob, 10., |e| {
                stacks
                    .entity_stack(e)
                    .and_then(|b| items::item(&b))
                    .is_some_and(|i| is_food(&i) && s.follows(&i))
            });
            match phase {
                goal_phase::CAN_START | goal_phase::CONTINUE => near.is_some(),
                goal_phase::TICK => {
                    if let Some((id, at)) = near {
                        if items::distance(v.position, at) > 1. {
                            ai.walk_to(mob, at, 1.);
                        } else {
                            es.with_entity(world, id, |e| {
                                let Some(raw) = stacks.entity_stack(e) else {
                                    return;
                                };
                                let Some(item) = items::item(&raw) else {
                                    return;
                                };
                                if is_food(&item)
                                    && s.feed(&item)
                                    && let Some(one) = stacks.take_one(e, &raw)
                                {
                                    if s.save(mob) {
                                        plant_sound(world, mob);
                                        ai.stop(mob);
                                    } else {
                                        stacks.spawn(world, at, [0.; 3], &one);
                                    }
                                }
                            });
                        }
                    }
                    false
                }
                _ => false,
            }
        }
        BEAM => {
            let Some(state) = mushroom_state(&s) else {
                return false;
            };
            if s.count == 0 || s.beam < 0 {
                return false;
            }
            if phase == goal_phase::CAN_START {
                if s.delay > 0 {
                    s.delay -= 1;
                    s.save(mob);
                    return false;
                }
                s.delay = 70 + random(150) as u32;
                s.target = search(world, pos(v.position), state);
                return s.save(mob) && s.target.is_some();
            }
            let Some([x, y, z]) = s.target else {
                return false;
            };
            let p = Pos { x, y, z };
            if read(world, p) != Some(state) || items::distance(v.position, center(p)) >= 32. {
                return false;
            }
            if phase == goal_phase::CONTINUE {
                return true;
            }
            if phase == goal_phase::TICK {
                if !visible(world, mob, p) {
                    ai.walk_to(mob, center(p), 1.);
                    return false;
                }
                if mobs::require().is_ok_and(|m| m.is_in_love(mob) != Some(true)) {
                    ai.stop(mob);
                }
                ai.look_at(mob, center(p));
                if s.beam % 20 == 0 {
                    sound(world, mob, "alexsmobs:mungus_laser_loop");
                }
                if let Ok(e) = effects::require() {
                    let t = center(p);
                    let at = std::array::from_fn(|i| (v.position[i] + t[i]) * 0.5);
                    e.particles(world, "minecraft:mycelium", at, [0.3; 3], 0., 1);
                }
                if s.advance_beam() {
                    let grew = grow(world, p, state);
                    sound(world, mob, "alexsmobs:mungus_laser_end");
                    if grew {
                        sound(world, mob, "alexsmobs:mungus_laser_grow");
                    }
                    s.finish_beam();
                }
                s.save(mob);
            }
            false
        }
        _ => false,
    }
}
pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    world.block_solid(offset(check.position, 0, -1, 0)) == Some(true)
}
pub fn require() -> Result<(), InterfaceUnavailable> {
    mobs::require()?.require_extension(mobs::MobsExtension::DeathTicks)?;
    content::require()?.require_extension(content::WorldExtension::BiomeSections)?;
    moddedmc_api::worldgen_lookup::require()?;
    effects::require()?.require_mob_sounds()?;
    effects::require()?.require_game_events()?;
    stacks::require()?.require_damage()?;
    content::require()?.require_extension(content::WorldExtension::Bonemeal)?;
    Ok(())
}
pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let m = mobs::require().map_err(missing)?;
    m.add_mob(
        reg,
        &Mob {
            id: KIND,
            carrier: "minecraft:cow",
            attributes: &[
                ("minecraft:max_health", 15.),
                ("minecraft:movement_speed", 0.25),
                ("minecraft:follow_range", 16.),
                ("minecraft:attack_damage", 2.),
            ],
        },
    )?;
    entities::require().map_err(missing)?.mob_geometry(
        reg,
        KIND,
        [0.75, 1.45, 1.45 * 0.85],
        false,
        "",
    )?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: "minecraft:mushroom_fields|terralith:mirage_isles",
            category: SpawnCategory::Creature,
            weight: 4,
            min_count: 3,
            max_count: 5,
            location: SpawnLocation::OnGround,
            carrier_rules: false,
        },
        super::spawn_rule,
    )?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "alexsmobs:mungus_idle",
        "alexsmobs:mungus_hurt",
        "alexsmobs:mungus_hurt",
        "",
    )?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, KIND)?;
    for (key, priority, controls) in [
        (ITEMS, 1, goal_control::MOVE),
        (TEMPT, 3, goal_control::MOVE | goal_control::LOOK),
        (BEAM, 5, goal_control::MOVE | goal_control::LOOK),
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
    m.add_breeding_goal(reg, KIND, 0, 1.)?;
    interaction::require()
        .map_err(missing)?
        .on_use_mob(reg, KIND, super::pack2::use_mob)?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        KIND,
        0,
        Some(super::pack5::lifecycle_tick),
        None,
    )?;
    entities::require()
        .map_err(missing)?
        .on_damage_accepted(reg, KIND, super::hurt)?;
    m.on_death_tick(reg, KIND, death_tick)?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mushroom_search_checks_positive_offsets_before_negative_ones() {
        assert_eq!(search_ring(0).collect::<Vec<_>>(), vec![(0, 0)]);
        assert_eq!(
            search_ring(1).collect::<Vec<_>>(),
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
    }
    #[test]
    fn feeding_and_shearing_preserve_species_and_capacity() {
        let mut s = State {
            count: 0,
            ..Default::default()
        };
        assert!(s.feed(MUSHROOMS[2]));
        assert!(!s.feed(MUSHROOMS[0]));
        for _ in 0..4 {
            assert!(s.feed(MUSHROOMS[2]));
        }
        assert!(!s.feed(MUSHROOMS[2]));
        for _ in 0..5 {
            assert!(s.shear());
        }
        assert_eq!((s.count, s.mushroom, s.beam), (0, None, -1200));
        assert!(s.feed(MUSHROOMS[0]));
    }
    #[test]
    fn configured_food_survives_serialization_and_retains_its_kind_until_sheared() {
        let mut state = State {
            count: 0,
            ..Default::default()
        };
        assert!(state.feed("example:giant_fungus"));
        let bytes = serde_json::to_vec(&state).unwrap();
        let mut saved: State = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(saved.mushroom_name(), Some("example:giant_fungus"));
        assert!(!saved.feed(MUSHROOMS[0]));
        assert!(saved.shear());
        assert_eq!(saved.mushroom_name(), None);
    }

    #[test]
    fn timers_match_release_boundaries() {
        let mut s = State {
            count: 1,
            egg_time: 1,
            ..Default::default()
        };
        assert!(!s.egg_due(false));
        assert_eq!(s.egg_time, 1);
        assert!(s.egg_due(true));
        for _ in 0..200 {
            assert!(!s.advance_beam());
        }
        assert!(s.advance_beam());
        s.finish_beam();
        assert_eq!((s.beam, s.count), (-1200, 0));
        assert!((24000..48000).contains(&egg_time()));
    }
    #[test]
    fn spread_occurs_only_on_death_tick_nineteen() {
        let mut s = State {
            count: 5,
            ..Default::default()
        };
        assert_eq!(
            (0..=20)
                .filter(|&tick| death_spread_due(&s, true, tick, 2))
                .collect::<Vec<_>>(),
            vec![19]
        );
        assert!(!death_spread_due(&s, false, 19, 2));
        assert!(!death_spread_due(&s, true, 19, 0));
        assert!(death_spread_due(&s, true, 19, 1));
        s.explosion_disabled = true;
        assert!(!death_spread_due(&s, true, 19, 2));
        s.explosion_disabled = false;
        s.count = 4;
        assert!(!death_spread_due(&s, true, 19, 2));
    }
    #[test]
    fn fungus_mapping_matches_release() {
        assert_eq!(
            replacement_tag("minecraft:mycelium"),
            "alexsmobs:mungus_replace_mushroom"
        );
        assert_eq!(
            replacement_tag("minecraft:crimson_nylium"),
            "alexsmobs:mungus_replace_nether"
        );
        assert_eq!(
            replacement_tag("minecraft:warped_nylium"),
            "alexsmobs:mungus_replace_nether"
        );
    }
    #[test]
    fn restoration_samples_source_quart_order_and_negative_chunks() {
        let cells = restoration_quarts(Pos {
            x: -1,
            y: -43,
            z: -17,
        });
        assert_eq!(
            cells[0],
            Pos {
                x: -4,
                y: -11,
                z: -8
            }
        );
        assert_eq!(
            cells[3],
            Pos {
                x: -1,
                y: -11,
                z: -8
            }
        );
        assert_eq!(
            cells[4],
            Pos {
                x: -4,
                y: -11,
                z: -7
            }
        );
        assert_eq!(
            cells[16],
            Pos {
                x: -4,
                y: -10,
                z: -8
            }
        );
        assert_eq!(
            cells[63],
            Pos {
                x: -1,
                y: -8,
                z: -5
            }
        );
    }
}
