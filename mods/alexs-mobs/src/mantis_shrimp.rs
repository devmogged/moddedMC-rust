//! Mantis shrimp from Alex's Mobs 1.22.9.
use super::{pack2_items as items, random};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, World},
    effects,
    entities::{self, Entity, EntityChange},
    interaction::{self, UseMob, UseResult},
    mob_ai::{self, Goal, goal_control, goal_phase},
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    stacks, tags,
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:mantis_shrimp";
pub const SIT: u64 = 63041;
pub const FOLLOW: u64 = 63042;
pub const MELEE: u64 = 63043;
pub const WATER: u64 = 63044;
const LURE: super::release_diets::Tempt = super::release_diets::Tempt::MANTIS_SHRIMP.calm();
pub const TEMPT: u64 = 63045;
pub const WANDER: u64 = 63046;
pub const BREAK: u64 = 63047;
pub const FRY: u64 = 63048;
const TAME: &str = "alexsmobs:mantis_shrimp_tameables";
const BREED: &str = "alexsmobs:mantis_shrimp_breedables";
const WHITE: &str = "#alexsmobs:spawns_white_mantis_shrimp";
const TARGETS: &str = "alexsmobs:mantis_shrimp_targets";
const MAX_MOISTURE: i32 = 60000;
const CARRIER_AIR: i32 = 300;
const FRYABLE: &str = "alexsmobs:shrimp_rice_fryables";

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
struct Work {
    target: Option<[i32; 3]>,
    delay: u32,
    timeout: i32,
    idle: u32,
    was_lit: bool,
    max_stay: i32,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct State {
    owner: Option<[u8; 16]>,
    command: u8,
    feedings: u32,
    moisture: i32,
    dry_delay: i32,
    variant: u8,
    held: Option<Vec<u8>>,
    punch: u8,
    cooldown: u8,
    follow_delay: u8,
    last_hit: Option<i32>,
    owner_hit: Option<i32>,
    owner_attack: Option<i64>,
    destination: Option<[f64; 3]>,
    #[serde(default)]
    breaking: Work,
    #[serde(default)]
    frying: Work,
    #[serde(default)]
    punch_progress: u8,
    #[serde(default)]
    tempt_cooldown: u8,
}
impl Default for State {
    fn default() -> Self {
        Self {
            owner: None,
            command: 0,
            feedings: 0,
            moisture: MAX_MOISTURE,
            dry_delay: 0,
            variant: random(4) as u8,
            held: None,
            punch: 0,
            cooldown: 0,
            follow_delay: 0,
            last_hit: None,
            owner_hit: None,
            owner_attack: None,
            destination: None,
            breaking: Work::default(),
            frying: Work::default(),
            punch_progress: 0,
            tempt_cooldown: 0,
        }
    }
}
impl State {
    fn load(mob: Entity<'_>) -> Self {
        crate::load_mob_state_cached_custom(mob, |mob| {
            let data = mobs::require().ok().and_then(|m| m.state(mob));
            match data.as_deref() {
                Some([]) => {
                    // Save the initial moisture and random variant before the cache
                    // suppresses unchanged writes for NoAI or hydrated shrimp.
                    let initial = Self::default();
                    initial.save(mob);
                    initial
                }
                Some(bytes) => serde_json::from_slice(bytes).unwrap_or_default(),
                None => Self::default(),
            }
        })
    }
    fn save(&self, mob: Entity<'_>) -> bool {
        crate::save_mob_state_cached(mob, self)
    }
    fn bucket(&self) -> bool {
        self.held.as_deref().and_then(items::item).as_deref() == Some("minecraft:water_bucket")
    }
    fn moisture_tick(&mut self, wet: bool, no_ai: bool) -> bool {
        if no_ai {
            return false;
        }
        if wet || self.bucket() {
            self.moisture = MAX_MOISTURE;
            return false;
        }
        self.moisture = self.moisture.saturating_sub(1);
        if self.moisture <= 0 {
            let due = self.dry_delay <= 0;
            self.dry_delay -= 1;
            if due {
                self.command = 0;
                self.dry_delay = 20;
                return true;
            }
        }
        false
    }
    fn punch_tick(&mut self) -> bool {
        let hit = self.punch == 2;
        if self.punch > 0 {
            self.punch_progress = (self.punch_progress + 4).min(8);
        } else {
            self.punch_progress = self.punch_progress.saturating_sub(1);
        }
        self.punch = self.punch.saturating_sub(1);
        self.cooldown = self.cooldown.saturating_sub(1);
        hit
    }
    fn punch_effects(&self) -> (bool, bool) {
        (
            self.punch > 0 && self.punch_progress == 4,
            self.punch > 0 && self.punch_progress == 8,
        )
    }
    fn stop_temptation(&mut self) {
        self.tempt_cooldown = 100;
    }
    fn can_start_temptation(&self) -> bool {
        self.tempt_cooldown == 0
    }
    fn tick_temptation(&mut self) {
        self.tempt_cooldown = self.tempt_cooldown.saturating_sub(1);
    }
}
fn tames(feedings: u32, roll: u64) -> bool {
    feedings > 30 || (feedings > 10 && roll == 0)
}
fn pos(p: [f64; 3]) -> Pos {
    Pos::from_coords(p)
}
fn water(world: World<'_>, p: Pos) -> bool {
    world
        .fluid_id(p)
        .is_some_and(|s| matches!(s.as_str(), "minecraft:water" | "minecraft:flowing_water"))
}
fn wet(world: World<'_>, e: Entity<'_>) -> bool {
    e.water_contact().map_or_else(
        || e.view().is_some_and(|v| water(world, pos(v.position))),
        |v| v.0,
    )
}
fn center(p: Pos) -> [f64; 3] {
    p.center()
}
fn offset(p: Pos, x: i32, y: i32, z: i32) -> Pos {
    p.offset(x, y, z)
}
fn read_block(world: World<'_>, p: Pos) -> Option<u32> {
    let mut state = [moddedmc_api::content::UNLOADED_STATE];
    (world.read(&[p], &mut state) && state[0] != moddedmc_api::content::UNLOADED_STATE)
        .then_some(state[0])
}
fn block_matches(c: content::Content, state: u32, item: &str) -> bool {
    c.block_item(state).as_deref() == Some(item) && item != "minecraft:air"
}
fn water_neighbor(world: World<'_>, p: Pos) -> bool {
    [
        (1, 0, 0),
        (-1, 0, 0),
        (0, 1, 0),
        (0, -1, 0),
        (0, 0, 1),
        (0, 0, -1),
    ]
    .into_iter()
    .any(|(x, y, z)| water(world, offset(p, x, y, z)))
}
fn break_target(world: World<'_>, mob: Entity<'_>, at: [f64; 3], item: &str) -> Option<Pos> {
    let c = content::require().ok()?;
    let origin = pos(at);
    let eye = [at[0], at[1] + mob.eye_height().unwrap_or(1.02), at[2]];
    let wet = wet(world, mob);
    let mut candidates = Vec::new();
    let mut matching = std::collections::HashMap::new();
    // Java scans the closed 33-cube, with X changing fastest.
    for z in -16..=16 {
        for y in -16..=16 {
            let positions: Vec<_> = (-16..=16).map(|x| offset(origin, x, y, z)).collect();
            let mut states = [moddedmc_api::content::UNLOADED_STATE; 33];
            if !world.read(&positions, &mut states) {
                continue;
            }
            for (p, state) in positions.into_iter().zip(states) {
                if state != moddedmc_api::content::UNLOADED_STATE
                    && *matching
                        .entry(state)
                        .or_insert_with(|| block_matches(c, state, item))
                    && (!wet || water_neighbor(world, p))
                {
                    candidates.push(p);
                }
            }
        }
    }
    let middle = |p: Pos| [p.x as f64 + 0.5, p.y as f64 + 0.5, p.z as f64 + 0.5];
    candidates.sort_by(|a, b| {
        let distance = |p| {
            eye.into_iter()
                .zip(middle(p))
                .map(|(x, y)| (x - y).powi(2))
                .sum::<f64>()
        };
        distance(*a).total_cmp(&distance(*b))
    });
    candidates.into_iter().find(|p| {
        world
            .raycast(eye, middle(*p), Some(mob.id()))
            .is_some_and(|(block, _)| block.is_none_or(|hit| hit == *p))
    })
}
fn break_reached(at: [f64; 3], target: Pos) -> bool {
    let p = pos(at);
    let dx = f64::from(p.x - target.x);
    let dz = f64::from(p.z - target.z);
    dx * dx + dz * dz < 2.3 * 2.3 && (f64::from(target.y) - at[1] - 0.6).abs() <= 2.
}
fn stop_break(work: &mut Work) {
    work.target = None;
    work.timeout = 0;
    work.delay = 50;
}
fn break_tick(work: &mut Work, reached: bool) -> bool {
    if reached {
        work.timeout -= 1;
        if work.idle >= 2 {
            work.idle = 0;
            return true;
        }
        work.idle += 1;
    } else {
        work.timeout += 1;
    }
    false
}
fn furnace(selector: &str) -> bool {
    matches!(
        selector.split('[').next(),
        Some("minecraft:furnace" | "minecraft:blast_furnace" | "minecraft:smoker")
    )
}
fn fryable_block(world: World<'_>, p: Pos) -> Option<bool> {
    let c = content::require().ok()?;
    let above = c.describe_state(read_block(world, offset(p, 0, 1, 0))?)?;
    if !matches!(
        above.as_str(),
        "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
    ) {
        return None;
    }
    let state = c.describe_state(read_block(world, p)?)?;
    if furnace(&state) {
        Some(state.contains("lit=true"))
    } else {
        tags::require()
            .ok()?
            .contains("block", "minecraft:campfires", state.split('[').next()?)
            .then_some(false)
    }
}
fn set_furnace_lit(world: World<'_>, p: Pos, lit: bool) {
    let Ok(c) = content::require() else { return };
    let Some(state) = read_block(world, p) else {
        return;
    };
    let Some(selector) = c.describe_state(state) else {
        return;
    };
    if furnace(&selector) {
        let next = if lit {
            selector.replace("lit=false", "lit=true")
        } else {
            selector.replace("lit=true", "lit=false")
        };
        if let Some(next) = c.state(&next)
            && state != next
        {
            world.compare_state(p, state, next);
        }
    }
}
fn fry_target(world: World<'_>, origin: Pos) -> Option<(Pos, bool)> {
    // MoveToBlockGoal searches successive square rings.
    for y in [-1, 0, -2] {
        for r in 0_i32..8 {
            for x in (0..=r)
                .flat_map(|n| {
                    if n == 0 {
                        [Some(0), None]
                    } else {
                        [Some(n), Some(-n)]
                    }
                })
                .flatten()
            {
                for z in (0..=r)
                    .flat_map(|n| {
                        if n == 0 {
                            [Some(0), None]
                        } else {
                            [Some(n), Some(-n)]
                        }
                    })
                    .flatten()
                {
                    if x.abs().max(z.abs()) != r {
                        continue;
                    }
                    let p = offset(origin, x, y, z);
                    if let Some(lit) = fryable_block(world, p) {
                        return Some((p, lit));
                    }
                }
            }
        }
    }
    None
}
fn fry_tick(work: &mut Work, reached: bool) -> bool {
    if reached {
        work.timeout -= 1;
        work.idle += 1;
        if work.idle > 200 {
            work.idle = 0;
            return true;
        }
    } else {
        work.timeout += 1;
        work.idle = 0;
    }
    false
}
fn fried_rice(held: &[u8]) -> Option<Vec<u8>> {
    let raw: super::MobNbt = fastnbt::from_bytes(held).ok()?;
    let count = raw.get("count")?.clone();
    fastnbt::to_bytes(&super::MobNbt::from([
        (
            "id".into(),
            fastnbt::Value::String("alexsmobs:shrimp_fried_rice".into()),
        ),
        ("count".into(), count),
    ]))
    .ok()
}
fn sound(world: World<'_>, mob: Entity<'_>, id: &str) {
    super::desert::mob_sound(world, mob, id, 1.);
}
fn eat(world: World<'_>, mob: Entity<'_>) {
    sound(world, mob, "minecraft:entity.strider.eat");
    if let (Ok(e), Some(v)) = (effects::require(), mob.view()) {
        e.emit_game_event(world, "minecraft:eat", v.position, Some(mob.id()));
    }
}
fn eligible(e: Entity<'_>, s: &State) -> bool {
    let Ok(m) = mobs::require() else { return false };
    e.is_attackable() == Some(true)
        && !matches!(m.game_mode(e), Some(1 | 3))
        && s.owner.is_none_or(|owner| {
            m.uuid(e) != Some(owner)
                && m.pet_owner(e) != Some(owner)
                && (m.kind(e) != Some(KIND) || State::load(e).owner != Some(owner))
        })
}
fn current(world: World<'_>, mob: Entity<'_>, s: &State) -> Option<(i32, [f64; 3])> {
    let id = mob_ai::require().ok()?.target(mob)?;
    entities::require()
        .ok()?
        .with_entity(world, id, |e| {
            eligible(e, s)
                .then(|| e.view().map(|v| (id, v.position)))
                .flatten()
        })
        .flatten()
}
fn acquire(world: World<'_>, mob: Entity<'_>, s: &mut State) {
    let (Ok(ai), Ok(es), Ok(m)) = (mob_ai::require(), entities::require(), mobs::require()) else {
        return;
    };
    if s.command == 2 {
        ai.set_target(world, mob, None);
        return;
    }
    let owner_id = s.owner.and_then(|u| m.by_uuid(world, &u));
    if let Some((id, stamp)) =
        owner_id.and_then(|id| es.with_entity(world, id, |e| ai.last_hurt_by(e)).flatten())
        && s.owner_hit != Some(stamp)
    {
        s.owner_hit = Some(stamp);
        if es
            .with_entity(world, id, |e| eligible(e, s))
            .unwrap_or(false)
        {
            ai.set_target(world, mob, Some(id));
            return;
        }
    }
    if let Some((id, stamp)) =
        owner_id.and_then(|id| es.with_entity(world, id, |e| m.last_hurt_mob(e)).flatten())
        && s.owner_attack != Some(stamp)
    {
        s.owner_attack = Some(stamp);
        if es
            .with_entity(world, id, |e| eligible(e, s))
            .unwrap_or(false)
        {
            ai.set_target(world, mob, Some(id));
            return;
        }
    }
    if current(world, mob, s).is_some() {
        return;
    }
    ai.set_target(world, mob, None);
    if s.command != 3
        && random(120) == 0
        && let Some((id, _)) = items::nearest(world, mob, 32., |e| {
            eligible(e, s)
                && tags::require().is_ok_and(|t| {
                    t.contains("entity_type", TARGETS, m.kind(e).unwrap_or(e.registry_id()))
                })
        })
    {
        ai.set_target(world, mob, Some(id));
        return;
    }
    if let Some((id, stamp)) = ai.last_hurt_by(mob)
        && s.last_hit != Some(stamp)
    {
        s.last_hit = Some(stamp);
        if es
            .with_entity(world, id, |e| eligible(e, s))
            .unwrap_or(false)
        {
            ai.set_target(world, mob, Some(id));
        }
    }
}
fn punch(world: World<'_>, mob: Entity<'_>, s: &State) {
    let (Ok(ai), Ok(es), Ok(m), Some(v), Some((id, at))) = (
        mob_ai::require(),
        entities::require(),
        mobs::require(),
        mob.view(),
        current(world, mob, s),
    ) else {
        return;
    };
    if items::distance(v.position, at) >= 2.8 {
        return;
    }
    es.with_entity(world, id, |e| {
        let Some(other) = e.view() else { return };
        let dx = at[0] - v.position[0];
        let dz = at[2] - v.position[2];
        let length = dx.hypot(dz).max(0.001);
        let resistance = (1.
            - e.attribute_value("minecraft:knockback_resistance")
                .unwrap_or(0.))
        .clamp(0., 1.);
        let strength = 1.7 * resistance;
        let lift = (1.
            - mob
                .attribute_value("minecraft:knockback_resistance")
                .unwrap_or(0.1))
        .clamp(0., 1.)
            * 0.8;
        e.change(&EntityChange {
            mask: entities::SET_MOTION,
            motion: [
                other.motion[0] * 0.5 + dx / length * strength,
                other.motion[1] + lift,
                other.motion[2] * 0.5 + dz / length * strength,
            ],
            ..Default::default()
        });
        if !wet(world, e) {
            m.set_on_fire(e, 40);
        }
        let fish = matches!(
            e.registry_id(),
            "minecraft:cod"
                | "minecraft:salmon"
                | "minecraft:tropical_fish"
                | "minecraft:pufferfish"
        );
        if (fish && s.owner.is_none() || e.registry_id() == "minecraft:shulker")
            && let Ok(loot) = mobs::require_loot()
        {
            loot.suppress(e);
        }
        let shulker = e.registry_id() == "minecraft:shulker";
        let damage = mob.attribute_value("minecraft:attack_damage").unwrap_or(3.) as f32;
        if ai.attack(world, mob, id, damage)
            && shulker
            && m.health(e).is_some_and(|(hp, _)| hp <= 0.)
            && let (Ok(stacks), Ok(bytes)) = (
                stacks::require(),
                fastnbt::to_bytes(&super::MobNbt::from([
                    (
                        "id".into(),
                        fastnbt::Value::String("minecraft:shulker_shell".into()),
                    ),
                    ("count".into(), fastnbt::Value::Int(1)),
                ])),
            )
        {
            stacks.spawn(world, at, [0.; 3], &bytes);
        }
    });
}
fn skin(variant: u8) -> &'static str {
    match variant {
        1 => "1",
        2 => "2",
        3 => "3",
        _ => "0",
    }
}

// The simulation stores quarter units of the original 0..2 punch progress.
fn punch_parts(progress: u8) -> [mobs::MobPart<'static>; 6] {
    let f = f32::from(progress.min(8)) / 8.0;
    let arm = |name: &'static str, side: f32| mobs::MobPart {
        translation: [side * f, -7.0 * f, 0.0],
        rotation: [70_f32.to_radians() * f, 0.0, 0.0],
        ..mobs::MobPart::new(name)
    };
    let fist = |name: &'static str, side: f32| mobs::MobPart {
        translation: [0.0, -2.0 * f, -2.0 * f],
        rotation: [
            -240_f32.to_radians() * f,
            0.0,
            side * 10_f32.to_radians() * f,
        ],
        ..mobs::MobPart::new(name)
    };
    let flapper = |name: &'static str, side: f32| mobs::MobPart {
        rotation: [0.0, side * 50_f32.to_radians() * f, 0.0],
        ..mobs::MobPart::new(name)
    };
    [
        arm("arm_left", -1.0),
        arm("arm_right", 1.0),
        fist("fist_left", -1.0),
        fist("fist_right", 1.0),
        flapper("flapper_left", -1.0),
        flapper("flapper_right", 1.0),
    ]
}

pub(super) fn tick(world: World<'_>, mob: Entity<'_>) {
    let Some(v) = mob.view() else { return };
    let mut s = State::load(mob);
    s.tick_temptation();
    if mob.age() == Some(1)
        && let Ok(goals) = mob_ai::require_goal_control()
    {
        use mob_ai::native_goal_kind as n;
        goals.add(mob, n::LOOK_AROUND, 8, 1., "");
        goals.add(mob, n::LOOK_AT_ENTITY, 8, 6., "minecraft:player");
    }
    let wet = wet(world, mob);
    let hydrated = wet
        || super::raining_on(world, mob, v.position)
        || moddedmc_api::equipment::require().is_ok_and(|equipment| {
            equipment.living_held_item(mob, true).as_deref() == Some("minecraft:water_bucket")
        });
    // The axolotl carrier otherwise deals a second dry-out at the end of its air clock.
    // This species breathes underwater and dehydrates only through its own moisture.
    mob.set_air_supply(CARRIER_AIR);
    let no_ai = mobs::require_lifecycle().is_ok_and(|lifecycle| lifecycle.no_ai(mob) == Some(true));
    if s.moisture_tick(hydrated, no_ai) && random(2) == 0 {
        mob.hurt("minecraft:dry_out", 1.);
    }
    if effects::require().is_ok_and(|e| e.has_effect(mob, "minecraft:levitation") == Some(true)) {
        mob.change(&EntityChange {
            mask: entities::SET_MOTION,
            motion: [v.motion[0], v.motion[1] * 0.5, v.motion[2]],
            ..Default::default()
        });
    }
    acquire(world, mob, &mut s);
    let (snap, bubbles) = s.punch_effects();
    if snap {
        sound(world, mob, "alexsmobs:mantis_shrimp_snap");
    }
    if bubbles
        && wet
        && let Ok(e) = effects::require()
    {
        e.particles(
            world,
            "minecraft:bubble",
            v.position,
            [0.6, 0.2, 0.6],
            0.2,
            10 + random(8) as u32,
        );
    }
    let previous_progress = s.punch_progress;
    if s.punch_tick() {
        punch(world, mob, &s);
    }
    if let Ok(presentation) = mobs::require_presentation() {
        presentation.set(world, mob, "", skin(s.variant));
        if s.punch_progress > 0 {
            presentation.set_parts(world, mob, &punch_parts(s.punch_progress));
        } else if previous_progress > 0 {
            presentation.set_parts(world, mob, &[]);
        }
    }
    s.save(mob);
}
pub(super) fn interact(click: &mut UseMob<'_>) -> UseResult {
    let (Some(mob), Some(player), Ok(m), Ok(ai)) =
        (click.mob, click.player, mobs::require(), mob_ai::require())
    else {
        return UseResult::Pass;
    };
    let Some(uuid) = m.uuid(player) else {
        return UseResult::Fail;
    };
    let raw = click.stack.read();
    let item = raw.as_deref().and_then(items::item).unwrap_or_default();
    let mut s = State::load(mob);
    if s.owner.is_none() && items::tagged(TAME, &item) {
        s.feedings = s.feedings.saturating_add(1);
        let success = tames(s.feedings, random(6));
        if success {
            s.owner = Some(uuid);
        }
        if !s.save(mob) {
            return UseResult::Fail;
        }
        if success {
            m.make_persistent(mob);
            ai.set_target(click.world, mob, None);
            ai.stop(mob);
        }
        if !click.creative {
            click.stack.shrink(1);
        }
        eat(click.world, mob);
        if success {
            m.award_advancement(player, "alexsmobs:alexsmobs/tame_mantis_shrimp", "tame");
        }
        m.tame_effect(click.world, mob, success);
        return UseResult::Success;
    }
    if s.owner.is_some() && items::tagged(BREED, &item) {
        return if m.feed_breeding(mob, player, &mut click.stack) {
            UseResult::Success
        } else {
            UseResult::Pass
        };
    }
    if s.owner.is_some() && items::tagged("minecraft:fishes", &item) {
        if m.health(mob).is_some_and(|(h, max)| h < max) && m.heal(mob, 5.) {
            if !click.creative {
                click.stack.shrink(1);
            }
            eat(click.world, mob);
            return UseResult::Success;
        }
        return UseResult::Pass;
    }
    if s.owner != Some(uuid) {
        return UseResult::Pass;
    }
    if click.sneaking || items::tagged("alexsmobs:shrimp_rice_fryables", &item) {
        if let Some(held) = s.held.take() {
            let (Ok(stacks), Some(v)) = (stacks::require(), mob.view()) else {
                return UseResult::Fail;
            };
            if !s.save(mob) {
                return UseResult::Fail;
            }
            if stacks
                .spawn(click.world, v.position, [0.; 3], &held)
                .is_none()
            {
                s.held = Some(held);
                s.save(mob);
                return UseResult::Fail;
            }
        } else {
            let Some(mut nbt) = raw.and_then(|b| fastnbt::from_bytes::<super::MobNbt>(&b).ok())
            else {
                return UseResult::Pass;
            };
            if item.is_empty() || item == "minecraft:air" {
                return UseResult::Pass;
            }
            nbt.insert("count".into(), fastnbt::Value::Int(1));
            let Ok(one) = fastnbt::to_bytes(&nbt) else {
                return UseResult::Fail;
            };
            s.held = Some(one);
            if !s.save(mob) {
                return UseResult::Fail;
            }
            click.stack.shrink(1);
        }
        if click.sneaking && item == "minecraft:water_bucket" {
            m.award_advancement(player, "alexsmobs:alexsmobs/mantis_shrimp_bucket", "tame");
        }
        return UseResult::Success;
    }
    s.command = (s.command + 1) % 4;
    if !s.save(mob) {
        return UseResult::Fail;
    }
    if s.command == 2 || s.command == 3 {
        ai.stop(mob);
        ai.set_target(click.world, mob, None);
    }
    m.message(
        player,
        [
            "Mantis shrimp is wandering",
            "Mantis shrimp is following",
            "Mantis shrimp is staying",
            "Mantis shrimp is breaking blocks",
        ][s.command as usize],
        true,
    );
    UseResult::Success
}
fn destination(world: World<'_>, at: Pos, want_water: bool) -> Option<[f64; 3]> {
    for _ in 0..32 {
        let mut p = Pos {
            x: at.x + random(33) as i32 - 16,
            y: at.y + 4,
            z: at.z + random(33) as i32 - 16,
        };
        for _ in 0..10 {
            let below = Pos { y: p.y - 1, ..p };
            if if want_water {
                water(world, p)
            } else {
                !water(world, p)
                    && world.block_solid(p) == Some(false)
                    && world.block_solid(below) == Some(true)
            } {
                return Some(center(p));
            }
            p.y -= 1;
        }
    }
    None
}
fn teleport_near(world: World<'_>, mob: Entity<'_>, owner: [f64; 3], moisture: i32) -> bool {
    let at = pos(owner);
    for _ in 0..10 {
        let p = Pos {
            x: at.x + random(7) as i32 - 3,
            y: at.y + random(3) as i32 - 1,
            z: at.z + random(7) as i32 - 3,
        };
        if (p.x as f64 - owner[0]).abs() < 2. && (p.z as f64 - owner[2]).abs() < 2. {
            continue;
        }
        let below = Pos { y: p.y - 1, ..p };
        let liquid = water(world, p) || water(world, below);
        let leaves = content::require()
            .ok()
            .and_then(|c| {
                let mut state = [0];
                world
                    .read(&[below], &mut state)
                    .then(|| c.describe_state(state[0]))
                    .flatten()
            })
            .is_some_and(|s| s.split('[').next().is_some_and(|s| s.ends_with("_leaves")));
        if (liquid || (moisture >= 2000 && !leaves && world.block_solid(below) == Some(true)))
            && entities::require().is_ok_and(|es| es.mob_spawn_clear(world, KIND, center(p)))
        {
            mob.set_position(center(p));
            return true;
        }
    }
    false
}
pub fn owns(key: u64) -> bool {
    matches!(
        key,
        SIT | FOLLOW | MELEE | WATER | TEMPT | WANDER | BREAK | FRY
    )
}
pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(ai), Ok(m), Ok(es), Some(v)) = (
        mob_ai::require(),
        mobs::require(),
        entities::require(),
        mob.view(),
    ) else {
        return false;
    };
    let mut s = State::load(mob);
    if phase == goal_phase::STOP {
        ai.stop(mob);
        if key == TEMPT {
            s.stop_temptation();
            s.save(mob);
        }
        if key == BREAK {
            stop_break(&mut s.breaking);
            s.save(mob);
        }
        if key == FRY {
            if !s.frying.was_lit
                && let Some([x, y, z]) = s.frying.target
            {
                set_furnace_lit(world, Pos { x, y, z }, false);
            }
            s.frying.target = None;
            s.frying.idle = 0;
            s.frying.timeout = 0;
            s.save(mob);
        }
        if matches!(key, WATER | WANDER) {
            s.destination = None;
            s.save(mob);
        }
        return false;
    }
    if key == SIT {
        if phase == goal_phase::TICK {
            ai.stop(mob);
        }
        return s.command == 2;
    }
    if s.command == 2 {
        return false;
    }
    match key {
        BREAK => {
            let Some(item) = s.held.as_deref().and_then(items::item) else {
                return false;
            };
            if s.command != 3 || current(world, mob, &s).is_some() {
                return false;
            }
            match phase {
                goal_phase::CAN_START => {
                    if m.age(mob).is_none_or(|age| age < 0) {
                        return false;
                    }
                    if s.breaking.delay > 0 {
                        s.breaking.delay -= 1;
                        s.save(mob);
                        return false;
                    }
                    s.breaking.delay = 100 + random(200) as u32;
                    s.breaking.target =
                        break_target(world, mob, v.position, &item).map(|p| [p.x, p.y, p.z]);
                    s.save(mob) && s.breaking.target.is_some()
                }
                goal_phase::CONTINUE => s.breaking.target.is_some() && s.breaking.timeout < 1200,
                goal_phase::TICK => {
                    let Some([x, y, z]) = s.breaking.target else {
                        return false;
                    };
                    let p = Pos { x, y, z };
                    ai.walk_to(mob, [x as f64 + 0.5, y as f64 + 0.5, z as f64 + 0.5], 1.);
                    let reached = break_reached(v.position, p);
                    if reached {
                        ai.look_at(mob, center(p));
                    }
                    if break_tick(&mut s.breaking, reached) {
                        // shortcut: the mob-griefing gamerule substitutes for Forge's entity-destroy hook.
                        if m.boolean_gamerule(world, "minecraft:mob_griefing") == Some(true)
                            && world.destroy_speed(p).is_some_and(|h| h >= 0.)
                            && let (Ok(c), Some(state)) = (content::require(), read_block(world, p))
                            && block_matches(c, state, &item)
                        {
                            world.destroy(p, true);
                        }
                        stop_break(&mut s.breaking);
                        ai.stop(mob);
                    } else if reached {
                        s.punch = 4;
                    }
                    s.save(mob);
                    false
                }
                _ => false,
            }
        }
        FRY => {
            if !s
                .held
                .as_deref()
                .and_then(items::item)
                .is_some_and(|i| items::tagged(FRYABLE, &i))
            {
                return false;
            }
            match phase {
                goal_phase::CAN_START => {
                    if s.frying.delay > 0 {
                        s.frying.delay -= 1;
                        s.save(mob);
                        return false;
                    }
                    s.frying.delay = (200 + random(200) as u32).div_ceil(2);
                    let found = fry_target(world, pos(v.position));
                    s.frying.target = found.map(|(p, _)| [p.x, p.y, p.z]);
                    s.frying.was_lit = found.is_some_and(|(_, lit)| lit);
                    s.save(mob) && found.is_some()
                }
                goal_phase::CONTINUE => {
                    s.frying.timeout <= 1200
                        && s.frying.timeout >= -s.frying.max_stay
                        && s.frying.target.is_some_and(|[x, y, z]| {
                            fryable_block(world, Pos { x, y, z }).is_some()
                        })
                }
                goal_phase::START | goal_phase::TICK => {
                    let Some([x, y, z]) = s.frying.target else {
                        return false;
                    };
                    let p = Pos { x, y, z };
                    let above = offset(p, 0, 1, 0);
                    if phase == goal_phase::START {
                        s.frying.timeout = 0;
                        s.frying.max_stay = 1200 + random(1200 + random(1200)) as i32;
                        ai.walk_to(mob, center(above), 1.);
                    } else {
                        let reached = items::distance(
                            v.position,
                            [x as f64 + 0.5, y as f64 + 1.5, z as f64 + 0.5],
                        ) < f64::from(3.9_f32);
                        if reached {
                            if s.punch_progress == 0 {
                                s.punch = 4;
                            }
                            if !s.frying.was_lit {
                                set_furnace_lit(world, p, true);
                            }
                        } else if (s.frying.timeout + 1) % 40 == 0 {
                            ai.walk_to(mob, center(above), 1.);
                        }
                        if fry_tick(&mut s.frying, reached) {
                            if let Some(rice) = s.held.as_deref().and_then(fried_rice) {
                                s.held = Some(rice);
                            }
                            if !s.frying.was_lit {
                                set_furnace_lit(world, p, false);
                            }
                            s.frying.target = None;
                            ai.stop(mob);
                        }
                    }
                    s.save(mob);
                    false
                }
                _ => false,
            }
        }
        FOLLOW => {
            if s.command != 1 || current(world, mob, &s).is_some() {
                return false;
            }
            let Some(id) = s.owner.and_then(|u| m.by_uuid(world, &u)) else {
                return false;
            };
            es.with_entity(world, id, |e| {
                let Some(o) = e.view() else { return false };
                if m.game_mode(e) == Some(3) {
                    return false;
                }
                let d = items::distance(v.position, o.position);
                match phase {
                    goal_phase::CAN_START => d >= 4.,
                    goal_phase::CONTINUE => d > 2. && ai.navigating(mob),
                    goal_phase::START => {
                        s.follow_delay = 0;
                        s.save(mob);
                        false
                    }
                    goal_phase::TICK => {
                        ai.look_at(mob, o.position);
                        s.follow_delay = s.follow_delay.saturating_sub(1);
                        if s.follow_delay == 0 {
                            s.follow_delay = 10;
                            if d >= 12. && teleport_near(world, mob, o.position, s.moisture) {
                                ai.stop(mob);
                            } else {
                                ai.walk_to(mob, o.position, 1.3);
                            }
                            s.save(mob);
                        }
                        false
                    }
                    _ => false,
                }
            })
            .unwrap_or(false)
        }
        MELEE => {
            let Some((id, at)) = current(world, mob, &s) else {
                return false;
            };
            match phase {
                goal_phase::CAN_START | goal_phase::CONTINUE => true,
                goal_phase::TICK => {
                    ai.look_at(mob, at);
                    let reach = mob_ai::require_goal_control().is_ok_and(|g| {
                        let flags = g.target_predicates(mob, id);
                        flags & mob_ai::native_target_predicate::IN_MELEE_RANGE != 0
                            && flags & mob_ai::native_target_predicate::LINE_OF_SIGHT != 0
                    });
                    if reach {
                        ai.stop(mob);
                        if s.cooldown == 0 && s.punch == 0 {
                            s.punch = 4;
                            s.cooldown = 20;
                            s.save(mob);
                        }
                    } else {
                        ai.walk_to(mob, at, 1.2);
                    }
                    false
                }
                _ => false,
            }
        }
        WATER | WANDER => {
            let wet = wet(world, mob);
            let desired = !s.bucket();
            match phase {
                goal_phase::CAN_START => {
                    if key == WATER && wet == desired || key == WANDER && random(30) != 0 {
                        return false;
                    }
                    s.destination = destination(
                        world,
                        pos(v.position),
                        if key == WATER { desired } else { wet },
                    );
                    s.destination.is_some() && s.save(mob)
                }
                goal_phase::CONTINUE => {
                    s.destination.is_some()
                        && ai.navigating(mob)
                        && (key == WANDER || wet != desired)
                }
                goal_phase::START | goal_phase::TICK => {
                    if let Some(at) = s.destination {
                        ai.walk_to(mob, at, 1.);
                    }
                    false
                }
                _ => false,
            }
        }
        TEMPT => {
            if phase == goal_phase::CAN_START && !s.can_start_temptation() {
                return false;
            }
            let near = items::nearest_player(world, mob, 10., |p| LURE.attracts(p));
            match phase {
                goal_phase::CAN_START | goal_phase::CONTINUE => near.is_some(),
                goal_phase::TICK => {
                    if let Some((_, at)) = near {
                        ai.look_at(mob, at);
                        if items::distance(v.position, at) < 2.5 {
                            ai.stop(mob);
                        } else {
                            ai.walk_to(mob, at, LURE.speed);
                        }
                    }
                    false
                }
                _ => false,
            }
        }
        _ => false,
    }
}
pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    let mut p = check.position;
    while p.y > 1 && world.fluid_id(p).is_some_and(|f| f != "minecraft:empty") {
        p.y -= 1;
    }
    if p.y > world.sea_level().unwrap_or(63)
        || (world.in_biome(check.position, WHITE) == Some(true) && random(2) == 0)
    {
        return false;
    }
    let (Ok(c), Ok(t)) = (content::require(), tags::require()) else {
        return false;
    };
    let mut state = [0];
    world.read(&[p], &mut state)
        && c.describe_state(state[0]).is_some_and(|s| {
            t.contains(
                "block",
                "alexsmobs:mantis_shrimp_spawns",
                s.split('[').next().unwrap_or(&s),
            )
        })
}
fn spawned(world: World<'_>, mob: Entity<'_>, _: u8, _: u64, _: bool) -> bool {
    let mut s = State::load(mob);
    s.variant = if mob
        .view()
        .is_some_and(|v| world.in_biome(pos(v.position), WHITE) == Some(true))
    {
        3
    } else {
        random(3) as u8
    };
    s.save(mob)
}
fn bred(_: World<'_>, _: Entity<'_>, _: Entity<'_>, baby: Entity<'_>) {
    let s = State {
        variant: random(3) as u8,
        ..Default::default()
    };
    s.save(baby);
}
fn death(world: World<'_>, mob: Entity<'_>) {
    if let (Some(held), Ok(stacks), Some(v)) =
        (State::load(mob).held, stacks::require(), mob.view())
    {
        stacks.spawn(world, v.position, [0.; 3], &held);
    }
}
pub(super) fn hurt_allowed(world: World<'_>, mob: Entity<'_>, damage: &str, amount: f32) -> bool {
    if matches!(damage, "minecraft:drown" | "minecraft:in_wall") {
        return false;
    }
    if let (Ok(ai), Ok(es)) = (mob_ai::require(), entities::require())
        && let Some((source, direct)) = ai.damage_source()
        && [source, direct].into_iter().any(|id| {
            es.with_entity(world, id, |e| {
                matches!(
                    e.registry_id(),
                    "minecraft:shulker" | "minecraft:shulker_bullet"
                )
            })
            .unwrap_or(false)
        })
    {
        mob.set_incoming_damage((amount + 1.) * 0.33);
    }
    true
}
pub fn require() -> Result<(), InterfaceUnavailable> {
    let content = content::require()?;
    for extension in [
        content::WorldExtension::Survival,
        content::WorldExtension::Destroy,
        content::WorldExtension::DescribeState,
        content::WorldExtension::CompareState,
        content::WorldExtension::LocalRain,
    ] {
        content.require_extension(extension)?;
    }
    effects::require()?.require_mob_sounds()?;
    effects::require()?.require_game_events()?;
    mobs::require_loot()?;
    mobs::require_presentation()?.require_parts()?;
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
                ("minecraft:max_health", 20.),
                ("minecraft:knockback_resistance", 0.1),
                ("minecraft:armor", 8.),
                ("minecraft:follow_range", 32.),
                ("minecraft:attack_damage", 3.),
                ("minecraft:movement_speed", 0.3_f32 as f64),
            ],
        },
    )?;
    entities::require().map_err(missing)?.mob_geometry(
        reg,
        KIND,
        [1.25, 1.2, 1.2 * 0.85],
        false,
        "",
    )?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: "minecraft:warm_ocean|minecraft:mangrove_swamp",
            category: SpawnCategory::WaterCreature,
            weight: 15,
            min_count: 1,
            max_count: 4,
            location: SpawnLocation::InWater,
            carrier_rules: false,
        },
        super::spawn_rule,
    )?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "",
        "alexsmobs:mantis_shrimp_hurt",
        "alexsmobs:mantis_shrimp_hurt",
        "",
    )?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, KIND)?;
    for (key, priority, controls) in [
        (FRY, 0, goal_control::MOVE),
        (BREAK, 0, goal_control::MOVE | goal_control::LOOK),
        (SIT, 1, goal_control::MOVE | goal_control::JUMP),
        (FOLLOW, 2, goal_control::MOVE | goal_control::LOOK),
        (MELEE, 3, goal_control::MOVE | goal_control::LOOK),
        (WATER, 4, goal_control::MOVE),
        (
            TEMPT,
            LURE.priority,
            goal_control::MOVE | goal_control::LOOK,
        ),
        (WANDER, 7, goal_control::MOVE),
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
    super::release_goals::register(reg, KIND)?;
    m.on_spawned(reg, KIND, spawned)?;
    m.on_bred(reg, KIND, bred)?;
    m.on_death(reg, KIND, death)?;
    ai.on_hurt(reg, KIND, super::hurt_veto)?;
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
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rendered_skin_and_punch_follow_release_progress() {
        assert_eq!([0, 1, 2, 3, 255].map(skin), ["0", "1", "2", "3", "0"]);
        let mut s = State {
            punch: 4,
            ..State::default()
        };
        for expected in [4, 8, 8, 8, 7, 6, 5, 4, 3, 2, 1, 0] {
            s.punch_tick();
            assert_eq!(s.punch_progress, expected);
            let [left, right, lf, rf, flap_l, flap_r] = punch_parts(expected);
            let f = f32::from(expected) / 8.0;
            assert_eq!(left.translation, [-f, -7.0 * f, 0.0]);
            assert_eq!(right.translation, [f, -7.0 * f, 0.0]);
            assert_eq!(lf.translation, [0.0, -2.0 * f, -2.0 * f]);
            assert_eq!(lf.rotation[0], -240_f32.to_radians() * f);
            assert_eq!(rf.rotation[2], 10_f32.to_radians() * f);
            assert_eq!(lf.rotation[2], -rf.rotation[2]);
            assert_eq!(flap_l.rotation[1], -flap_r.rotation[1]);
            assert_eq!(flap_r.rotation[1], 50_f32.to_radians() * f);
        }
    }

    #[test]
    fn no_ai_preserves_moisture_and_dry_out_resumes_after_reenable() {
        let mut state = State {
            moisture: 1,
            command: 2,
            ..State::default()
        };
        assert!(!state.moisture_tick(false, true));
        assert!(!state.moisture_tick(true, true));
        assert_eq!((state.moisture, state.command, state.dry_delay), (1, 2, 0));

        assert!(state.moisture_tick(false, false));
        assert_eq!((state.moisture, state.command, state.dry_delay), (0, 0, 20));
        assert!(!state.moisture_tick(false, false));
        assert_eq!(state.dry_delay, 19);
        assert!(!state.moisture_tick(true, false));
        assert_eq!(state.moisture, MAX_MOISTURE);
    }
}
