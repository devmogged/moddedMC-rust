//! Rain frog from Alex's Mobs 1.22.9 (EntityRainFrog).
use super::{pack2_items as items, random};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::WeatherState,
    content::{self, World, WorldExtension},
    effects,
    entities::{self, EntitiesExtension, Entity},
    interaction::{self, UseMob, UseResult},
    mob_ai::{self, Goal, goal_control, goal_phase, native_goal_kind as native},
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    stacks, tags,
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:rain_frog";
pub const TEMPT: u64 = 659811;
pub const AVOID: u64 = 659812;
pub const BURROW: u64 = 659813;
pub const WANDER: u64 = 659814;
pub const ITEMS: u64 = 659815;
const INSECTS: &str = "alexsmobs:insect_items";
const FOOD: &str = "alexsmobs:rain_frog_breedables";
const BIOMES: &str = "minecraft:desert|terralith:ancient_sands|terralith:desert_canyon|terralith:desert_oasis|terralith:desert_spires|terralith:sandstone_valley|terralith:red_oasis";

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct State {
    variant: u8,
    disturbed: bool,
    weather_cooldown: i32,
    burrow_cooldown: u16,
    burrowed: bool,
    burrowed_time: u16,
    sand: Option<[i32; 3]>,
    stance: u8,
    attack: u8,
    dance: u16,
    record_playing: bool,
    item_target: Option<i32>,
    repath: u8,
    ambient: u8,
    tempt_delay: u16,
}
impl State {
    fn can_tempt(&mut self) -> bool {
        if self.tempt_delay == 0 {
            return true;
        }
        self.tempt_delay -= 1;
        false
    }
    fn load(mob: Entity<'_>) -> Self {
        mobs::require()
            .ok()
            .and_then(|m| m.state(mob))
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_else(|| Self {
                variant: random(3) as u8,
                ..Self::default()
            })
    }
    fn save(&self, mob: Entity<'_>) {
        if let (Ok(m), Ok(b)) = (mobs::require(), serde_json::to_vec(self)) {
            m.set_state(mob, &b);
        }
    }
    fn frozen(&self) -> bool {
        self.burrowed || self.dance > 0
    }
    fn dig(&mut self, stance_roll: u64, cooldown_roll: u64) -> bool {
        if !self.burrowed && self.disturbed {
            return false;
        }
        self.stance = 20 + (stance_roll % 30) as u8;
        self.burrowed = false;
        self.sand = None;
        self.disturbed = true;
        self.burrow_cooldown = self
            .burrow_cooldown
            .saturating_add(150 + (cooldown_roll % 120) as u16);
        true
    }
    fn hurt(&mut self, roll: u64) {
        if self.stance == 0 {
            self.stance = 30 + (roll % 20) as u8;
        }
        self.burrowed = false;
        self.sand = None;
    }
    fn found_food(&mut self) {
        self.burrowed = false;
        self.sand = None;
        self.burrow_cooldown = self.burrow_cooldown.saturating_add(50);
    }
    fn finish_burrow(&mut self, roll: u64) {
        self.burrowed = false;
        self.sand = None;
        self.burrowed_time = 0;
        self.burrow_cooldown = 120 + (roll % 1200) as u16;
    }
    fn tick_dance(&mut self, playing: bool, roll: u64, cycle: bool) -> bool {
        if playing && !self.record_playing && self.weather_cooldown == 0 {
            self.dance = 240 + (roll % 200) as u16;
        }
        self.record_playing = playing;
        if !playing {
            self.dance = 0;
        }
        if self.dance > 0 {
            self.burrowed = false;
            self.sand = None;
            self.dance -= 1;
        }
        self.dance == 1 && self.weather_cooldown == 0 && cycle
    }
    fn advance(&mut self) {
        self.burrow_cooldown = self.burrow_cooldown.saturating_sub(1);
        if self.weather_cooldown > 0 {
            self.weather_cooldown -= 1;
        }
        self.stance = self.stance.saturating_sub(1);
        self.attack = self.attack.saturating_sub(1);
    }
    fn pose(&self) -> &'static str {
        if self.dance > 0 {
            "dancing"
        } else if self.burrowed {
            "burrowed"
        } else if self.attack > 0 {
            "attack"
        } else if self.stance > 0 {
            "stance"
        } else {
            ""
        }
    }
}
fn weather_change(old: WeatherState, roll: u64) -> (WeatherState, i32) {
    let time = 24000 + 1200 * (roll % 10) as i32;
    // Java nextInt(1) always yields zero: a dance toggles clear/rain, never thunder.
    let raining = !old.raining;
    (
        WeatherState {
            clear_time: if raining { 0 } else { time },
            rain_time: if raining { time } else { 0 },
            thunder_time: if raining { time } else { 0 },
            raining,
            thundering: false,
            ..old
        },
        time + 24000,
    )
}
fn pos(at: [f64; 3]) -> Pos {
    Pos {
        x: at[0].floor() as i32,
        y: at[1].floor() as i32,
        z: at[2].floor() as i32,
    }
}
fn below(p: Pos) -> Pos {
    Pos { y: p.y - 1, ..p }
}
fn block_tag(world: World<'_>, p: Pos, tag: &str) -> bool {
    let mut state = [0];
    world.read(&[p], &mut state)
        && content::require()
            .ok()
            .and_then(|c| c.describe_state(state[0]))
            .is_some_and(|id| {
                tags::require()
                    .is_ok_and(|t| t.contains("block", tag, id.split('[').next().unwrap_or(&id)))
            })
}
fn sand(world: World<'_>, p: Pos) -> bool {
    block_tag(world, p, "minecraft:sand")
}
fn find_sand(world: World<'_>, p: Pos) -> Option<[i32; 3]> {
    for z in p.z - 4..=p.z + 4 {
        for y in p.y - 1..=p.y {
            for x in p.x - 4..=p.x + 4 {
                if sand(world, Pos { x, y, z }) {
                    return Some([x, y, z]);
                }
            }
        }
    }
    None
}
fn food(id: &str) -> bool {
    items::tagged(FOOD, id)
}
fn insect(id: &str) -> bool {
    items::tagged(INSECTS, id)
}
fn tempting(world: World<'_>, mob: Entity<'_>) -> Option<(i32, [f64; 3])> {
    items::nearest(world, mob, 10., |e| {
        e.registry_id() == "minecraft:player"
            && mobs::require().ok().and_then(|m| m.game_mode(e)) != Some(3)
            && [e.player_selected_slot(), Some(40)]
                .into_iter()
                .flatten()
                .any(|slot| e.player_inventory_item(slot).is_some_and(|id| food(&id)))
    })
}
fn dropped(world: World<'_>, mob: Entity<'_>) -> Option<i32> {
    let st = stacks::require().ok()?;
    let es = entities::require().ok()?;
    let at = mob.view()?.position;
    es.entities_matching(
        world,
        at.map(|v| v - 8.5),
        at.map(|v| v + 9.5),
        mob.id(),
        moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
    )
    .into_iter()
    .filter_map(|id| {
        es.with_entity(world, id, |e| {
            let view = e.view()?;
            (view.kind & entities::ENTITY_ITEM != 0
                && e.age()? > 0
                && e.flags() & entities::ENTITY_ALIVE != 0
                && st
                    .entity_stack(e)
                    .and_then(|b| items::item(&b))
                    .is_some_and(|id| insect(&id)))
            .then_some((id, items::distance(at, view.position)))
        })
        .flatten()
    })
    .min_by(|a, b| a.1.total_cmp(&b.1))
    .map(|(id, _)| id)
}
fn snake(world: World<'_>, mob: Entity<'_>) -> Option<(i32, [f64; 3])> {
    let m = mobs::require().ok()?;
    items::nearest(world, mob, 9., |e| {
        m.kind(e) == Some(super::desert::RATTLESNAKE) && e.flags() & entities::ENTITY_ALIVE != 0
    })
}
pub fn owns(key: u64) -> bool {
    matches!(key, TEMPT | AVOID | BURROW | WANDER | ITEMS)
}

pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(ai), Some(v)) = (mob_ai::require(), mob.view()) else {
        return false;
    };
    let mut s = State::load(mob);
    if phase == goal_phase::STOP {
        if key == TEMPT {
            s.tempt_delay = 100;
        }
        if key == BURROW {
            s.finish_burrow(random(1200));
        }
        if key == ITEMS {
            s.item_target = None;
            s.repath = 0;
        }
        ai.stop(mob);
        s.save(mob);
        return false;
    }
    if s.dance > 0 || (s.burrowed && !matches!(key, BURROW | ITEMS)) {
        return false;
    }
    let p = pos(v.position);
    match key {
        BURROW => match phase {
            goal_phase::CAN_START => {
                if s.burrowed || s.burrow_cooldown != 0 || random(200) != 0 {
                    return false;
                }
                s.sand = find_sand(world, p);
                s.burrowed_time = 0;
                s.save(mob);
                return s.sand.is_some();
            }
            goal_phase::CONTINUE => {
                return s.burrowed_time < 300 && (s.burrowed || s.sand.is_some());
            }
            goal_phase::TICK => {
                if s.burrowed {
                    s.burrowed_time += 1;
                    if !sand(world, below(p)) {
                        s.burrowed = false;
                    }
                } else if let Some([x, y, z]) = s.sand {
                    ai.walk_to(
                        mob,
                        [f64::from(x) + 0.5, f64::from(y) + 1., f64::from(z) + 0.5],
                        1.,
                    );
                    if sand(world, below(p)) {
                        s.burrowed = true;
                        s.sand = None;
                        ai.stop(mob);
                    }
                }
            }
            _ => {}
        },
        WANDER => match phase {
            goal_phase::CAN_START => return random(20) == 0,
            goal_phase::CONTINUE => return ai.navigating(mob),
            goal_phase::START => {
                for _ in 0..10 {
                    let q = Pos {
                        x: p.x + random(21) as i32 - 10,
                        y: p.y + random(15) as i32 - 7,
                        z: p.z + random(21) as i32 - 10,
                    };
                    if world.block_solid(below(q)) == Some(true)
                        && world.block_solid(q) == Some(false)
                        && ai.walk_to(
                            mob,
                            [f64::from(q.x) + 0.5, f64::from(q.y), f64::from(q.z) + 0.5],
                            1.,
                        )
                    {
                        break;
                    }
                }
            }
            _ => {}
        },
        TEMPT => {
            if phase == goal_phase::CAN_START && !s.can_tempt() {
                s.save(mob);
                return false;
            }
            let Some((_, at)) = tempting(world, mob) else {
                return false;
            };
            match phase {
                goal_phase::CAN_START | goal_phase::CONTINUE => return true,
                goal_phase::START | goal_phase::TICK => {
                    ai.look_at(mob, at);
                    if items::distance(v.position, at) < 2.5 {
                        ai.stop(mob);
                    } else {
                        ai.walk_to(mob, at, 1.);
                    }
                }
                _ => {}
            }
        }
        AVOID => {
            let Some((_, at)) = snake(world, mob) else {
                return false;
            };
            let d = items::distance(v.position, at);
            match phase {
                goal_phase::CAN_START | goal_phase::CONTINUE => return true,
                goal_phase::START | goal_phase::TICK => {
                    let scale = 16. / d.max(0.1);
                    let dest = [
                        v.position[0] + (v.position[0] - at[0]) * scale,
                        v.position[1],
                        v.position[2] + (v.position[2] - at[2]) * scale,
                    ];
                    ai.walk_to(mob, dest, if d < 7. { 1. } else { 1.3 });
                }
                _ => {}
            }
        }
        ITEMS => {
            if phase == goal_phase::CAN_START {
                if world
                    .game_time()
                    .is_some_and(|t| !t.unsigned_abs().is_multiple_of(10))
                    && random(10) != 0
                {
                    return false;
                }
                s.item_target = dropped(world, mob);
                if s.item_target.is_some() {
                    s.found_food();
                    s.repath = 0;
                }
                s.save(mob);
                return s.item_target.is_some();
            }
            let (Some(id), Ok(es), Ok(st)) =
                (s.item_target, entities::require(), stacks::require())
            else {
                return false;
            };
            let found = es
                .with_entity(world, id, |e| {
                    let at = e.view()?.position;
                    let b = st.entity_stack(e)?;
                    (e.flags() & entities::ENTITY_ALIVE != 0
                        && items::item(&b).is_some_and(|id| insect(&id)))
                    .then_some((at, b))
                })
                .flatten();
            let Some((at, b)) = found else {
                return false;
            };
            if phase == goal_phase::CONTINUE {
                return ai.navigating(mob) || items::distance(v.position, at).powi(2) < 2.;
            }
            if matches!(phase, goal_phase::START | goal_phase::TICK) {
                if items::distance(v.position, at).powi(2) < 2. {
                    if es
                        .with_entity(world, id, |e| st.take_one(e, &b).is_some())
                        .unwrap_or(false)
                    {
                        s.attack = 10;
                        if let Ok(m) = mobs::require() {
                            m.heal(mob, 2.);
                        }
                    }
                    s.item_target = None;
                    ai.stop(mob);
                } else if s.repath == 0 {
                    ai.walk_to(mob, at, 1.);
                    s.repath = 30 + random(40) as u8;
                } else {
                    s.repath -= 1;
                }
            }
        }
        _ => return false,
    }
    s.save(mob);
    false
}

pub fn tick(world: World<'_>, mob: Entity<'_>) {
    let Some(v) = mob.view() else {
        return;
    };
    if mob.age() == Some(1)
        && let Ok(g) = mob_ai::require_goal_control()
    {
        for (kind, priority, speed, target) in [
            (native::SWIM, 0, 1., ""),
            (native::LOOK_AT_ENTITY, 7, 10., "minecraft:player"),
            (native::LOOK_AROUND, 8, 1., ""),
        ] {
            g.add(mob, kind, priority, speed, target);
        }
    }
    let mut s = State::load(mob);
    let playing = world
        .playing_jukebox_nearby(pos(v.position), 15)
        .unwrap_or(false);
    let weather = world.weather_state();
    // shortcut: the host reports active jukeboxes in a cube rather than exact record events/position.
    if s.tick_dance(
        playing,
        random(200),
        weather.is_some_and(|w| w.cycle_enabled),
    ) && let Some(old) = weather
    {
        let (next, cooldown) = weather_change(old, random(10));
        if world.set_weather_state(next) == Some(true) {
            s.weather_cooldown = cooldown;
        }
    }
    if s.frozen()
        && let Ok(ai) = mob_ai::require()
    {
        ai.stop(mob);
    }
    if s.disturbed
        && let Ok(m) = mobs::require()
    {
        m.make_persistent(mob);
    }
    // The static ambient sound registration cannot change with stance; emit the
    // distressed calls at the release interval while the stance is active.
    if s.stance > 0 {
        if s.ambient == 0 {
            if let Ok(fx) = effects::require() {
                fx.play_sound(
                    world,
                    v.position,
                    "alexsmobs:rain_frog_hurt",
                    effects::SOUND_NEUTRAL,
                    1.,
                    1.,
                );
            }
            s.ambient = 10;
        }
        s.ambient = s.ambient.saturating_sub(1);
    } else {
        s.ambient = 0;
    }
    if let Ok(p) = mobs::require_presentation() {
        p.set(
            world,
            mob,
            s.pose(),
            match s.variant {
                1 => "1",
                2 => "2",
                _ => "0",
            },
        );
    }
    s.advance();
    s.save(mob);
}
pub fn travel(mob: Entity<'_>) -> Option<[f64; 3]> {
    State::load(mob).frozen().then_some([0.; 3])
}
pub fn hurt(world: World<'_>, mob: Entity<'_>, damage: &str, amount: f32) -> bool {
    if damage == "minecraft:in_wall" {
        return false;
    }
    if amount > 0.
        && mob_ai::require()
            .ok()
            .and_then(|ai| ai.damage_source())
            .is_some_and(|(_, direct)| {
                entities::require()
                    .ok()
                    .and_then(|es| {
                        es.with_entity(world, direct, |e| {
                            e.view()
                                .is_some_and(|v| v.kind & entities::ENTITY_LIVING != 0)
                        })
                    })
                    .unwrap_or(false)
            })
    {
        let mut s = State::load(mob);
        s.hurt(random(20));
        s.save(mob);
    }
    true
}
pub fn interact(click: &mut UseMob<'_>) -> UseResult {
    let (Some(mob), Some(player), Ok(m), Some(raw)) =
        (click.mob, click.player, mobs::require(), click.stack.read())
    else {
        return UseResult::Pass;
    };
    let Some(id) = items::item(&raw) else {
        return UseResult::Pass;
    };
    if food(&id) && m.feed_breeding(mob, player, &mut click.stack) {
        return UseResult::Success;
    }
    if !items::tagged("minecraft:shovels", &id) {
        return UseResult::Pass;
    }
    let mut s = State::load(mob);
    if !s.dig(random(30), random(120)) {
        return UseResult::Pass;
    }
    if !click.creative {
        let Some(worn) = stacks::require().ok().and_then(|st| st.damage(&raw, 1)) else {
            return UseResult::Fail;
        };
        if worn.is_empty() {
            click.stack.shrink(1);
        } else {
            click.stack.write(&worn);
        }
    }
    s.save(mob);
    m.make_persistent(mob);
    if let (Ok(fx), Some(v)) = (effects::require(), mob.view()) {
        fx.play_sound(
            click.world,
            v.position,
            "minecraft:block.sand.break",
            effects::SOUND_NEUTRAL,
            1.,
            1.,
        );
        fx.emit_game_event(
            click.world,
            "minecraft:entity_interact",
            v.position,
            Some(mob.id()),
        );
    }
    UseResult::Success
}
fn bred(_: World<'_>, parent: Entity<'_>, _: Entity<'_>, baby: Entity<'_>) {
    State {
        variant: State::load(parent).variant,
        disturbed: true,
        ..State::default()
    }
    .save(baby);
    if let Ok(m) = mobs::require() {
        m.make_persistent(baby);
    }
}
fn spawn_allowed(sand: bool, weather: WeatherState) -> bool {
    sand && (weather.raining || weather.thundering)
}
pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    world.weather_state().is_some_and(|w| {
        spawn_allowed(
            block_tag(world, below(check.position), "alexsmobs:rain_frog_spawns"),
            w,
        )
    })
}
fn death(_: World<'_>, mob: Entity<'_>) {
    if let Ok(l) = mobs::require_loot() {
        l.suppress(mob);
    }
}
pub fn require() -> Result<(), InterfaceUnavailable> {
    let c = content::require()?;
    for ext in [
        WorldExtension::WeatherState,
        WorldExtension::PlayingJukebox,
        WorldExtension::BlockSolid,
        WorldExtension::DescribeState,
        WorldExtension::GameTime,
    ] {
        c.require_extension(ext)?;
    }
    let m = mobs::require()?;
    for ext in [
        mobs::MobsExtension::LogicalBreeding,
        mobs::MobsExtension::OffspringInitialization,
        mobs::MobsExtension::Taming,
    ] {
        m.require_extension(ext)?;
    }
    entities::require()?.require_extension(EntitiesExtension::PlayerInventory)?;
    mobs::require_presentation()?;
    mobs::require_loot()?;
    stacks::require()?.require_pickup()?;
    stacks::require()?.require_damage()?;
    effects::require()?.require_mob_sounds()?;
    effects::require()?.require_game_events()?;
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
                ("minecraft:max_health", 6.),
                ("minecraft:movement_speed", 0.2_f32 as f64),
                ("minecraft:follow_range", 16.),
                ("minecraft:attack_damage", 2.),
            ],
        },
    )?;
    entities::require()
        .map_err(missing)?
        .mob_geometry(reg, KIND, [0.55, 0.5, 0.425], false, "")?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: BIOMES,
            category: SpawnCategory::Ambient,
            weight: 10,
            min_count: 1,
            max_count: 3,
            location: SpawnLocation::OnGround,
            carrier_rules: false,
        },
        super::spawn_rule,
    )?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, KIND)?;
    for (key, priority, controls) in [
        (TEMPT, 1, goal_control::MOVE | goal_control::LOOK),
        (ITEMS, 1, goal_control::MOVE | goal_control::TARGET),
        (AVOID, 3, goal_control::MOVE),
        (BURROW, 5, goal_control::MOVE),
        (WANDER, 6, goal_control::MOVE),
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
    m.on_bred(reg, KIND, bred)?;
    m.on_death(reg, KIND, death)?;
    ai.on_hurt(reg, KIND, super::hurt_veto)?;
    interaction::require()
        .map_err(missing)?
        .on_use_mob(reg, KIND, super::pack2::use_mob)?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "alexsmobs:rain_frog_idle",
        "alexsmobs:rain_frog_hurt",
        "alexsmobs:rain_frog_hurt",
        "",
    )?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        KIND,
        0,
        Some(super::pack5::lifecycle_tick),
        Some(super::pack5::lifecycle_travel),
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn weather_cooldown_stays_ready_after_expiring() {
        let mut s = State {
            weather_cooldown: 1,
            ..Default::default()
        };
        s.advance();
        s.advance();
        assert_eq!(s.weather_cooldown, 0);
        s.tick_dance(true, 0, true);
        assert_eq!(s.dance, 239);
    }
    #[test]
    fn temptation_waits_for_one_hundred_admission_checks() {
        let mut s = State {
            tempt_delay: 100,
            ..Default::default()
        };
        for _ in 0..100 {
            assert!(!s.can_tempt());
        }
        assert!(s.can_tempt());
    }
    #[test]
    fn rain_or_thunder_on_sand_only() {
        for (raining, thundering) in [(false, false), (true, false), (false, true), (true, true)] {
            let w = WeatherState {
                raining,
                thundering,
                ..Default::default()
            };
            assert_eq!(spawn_allowed(true, w), raining || thundering);
            assert!(!spawn_allowed(false, w));
        }
    }
    #[test]
    fn dance_changes_weather_once_and_obeys_cooldown_and_gamerule() {
        let mut s = State {
            burrowed: true,
            ..Default::default()
        };
        let mut triggers = 0;
        for _ in 0..440 {
            if s.tick_dance(true, 199, true) {
                triggers += 1;
            }
        }
        assert_eq!(triggers, 1);
        assert!(!s.burrowed);
        s.tick_dance(false, 0, true);
        s.weather_cooldown = 48000;
        assert!(!s.tick_dance(true, 0, true));
        assert_eq!(s.dance, 0);
        s.tick_dance(false, 0, true);
        s.weather_cooldown = 0;
        for _ in 0..240 {
            assert!(!s.tick_dance(true, 0, false));
        }
        let (rain, cooldown) = weather_change(WeatherState::default(), 9);
        assert!(rain.raining);
        assert!(!rain.thundering);
        assert_eq!(rain.rain_time, 34800);
        assert_eq!(cooldown, 58800);
        let (clear, cooldown) = weather_change(rain, 0);
        assert!(!clear.raining);
        assert_eq!(clear.clear_time, 24000);
        assert_eq!(cooldown, 48000);
    }
    #[test]
    fn shovel_disturbance_and_food_wake() {
        let mut s = State {
            burrowed: true,
            ..Default::default()
        };
        assert!(s.dig(29, 119));
        assert!(s.disturbed);
        assert!(!s.frozen());
        assert_eq!(s.stance, 49);
        assert_eq!(s.burrow_cooldown, 269);
        assert!(!s.dig(0, 0));
        s.burrowed = true;
        s.found_food();
        assert!(!s.burrowed);
        assert_eq!(s.burrow_cooldown, 319);
        s.hurt(19);
        assert_eq!(s.stance, 49);
        s.stance = 0;
        s.hurt(19);
        assert_eq!(s.stance, 49);
        s.finish_burrow(1199);
        assert_eq!(s.burrow_cooldown, 1319);
    }

    #[test]
    fn stopping_burrow_replaces_existing_cooldown() {
        let mut s = State {
            burrowed: true,
            burrowed_time: 300,
            sand: Some([1, 2, 3]),
            burrow_cooldown: 269,
            ..Default::default()
        };
        s.finish_burrow(0);
        assert!(!s.burrowed);
        assert_eq!(s.burrowed_time, 0);
        assert_eq!(s.sand, None);
        assert_eq!(s.burrow_cooldown, 120);
        for _ in 0..120 {
            s.advance();
        }
        assert_eq!(s.burrow_cooldown, 0);
        s.finish_burrow(1199);
        assert_eq!(s.burrow_cooldown, 1319);
    }
}
