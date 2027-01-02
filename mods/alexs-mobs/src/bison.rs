//! Bison from Alex's Mobs 1.22.9.
use super::{pack2_items, random};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, World, WorldExtension},
    effects,
    entities::{self, Entity, EntityChange},
    interaction::{self, UseMob, UseResult},
    mob_ai::{self, Goal, goal_control, goal_phase, native_goal_kind as native},
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    stacks, tags,
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:bison";
pub const TARGET: u64 = 640201;
pub const MELEE: u64 = 640202;
pub const SPAR: u64 = 640203;
const WIDTH: f64 = 2.4_f32 as f64;
const FOOD: &str = crate::release_diets::food::BISON;
const BIOMES: &str = "minecraft:plains|minecraft:snowy_plains|minecraft:sunflower_plains|minecraft:meadow|biomesoplenty:field|biomesoplenty:forested_field|biomesoplenty:grassland|biomesoplenty:pasture|biomesoplenty:prairie|terralith:cold_shrubland|terralith:rocky_shrubland|terralith:steppe|terralith:valley_clearing";

type Identity = (i32, [u8; 16]);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
enum Animation {
    #[default]
    None,
    Prepare,
    Eat,
    Attack,
}
impl Animation {
    fn duration(self) -> u8 {
        match self {
            Self::None => 0,
            Self::Prepare => 40,
            Self::Eat => 35,
            Self::Attack => 15,
        }
    }
}

#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
struct State {
    initialized: bool,
    sheared: bool,
    snowy: bool,
    permanent_snow: bool,
    snow_checked: bool,
    feedings: u8,
    cooldown: u16,
    charging: bool,
    // Paired with the persisted native charge state, including after state-cache eviction.
    // As in EntityBison.hasChargedSpeed, only an actual transition sets the base speed.
    charged_speed_applied: bool,
    animation: Animation,
    frame: u8,
    target: Option<Identity>,
    retaliation: bool,
    last_hit: Option<i32>,
    partner: Option<Identity>,
    snow_break: u8,
}
impl State {
    fn load(mob: Entity<'_>) -> Self {
        crate::load_mob_state_cached(mob)
    }
    fn save(&self, mob: Entity<'_>) -> bool {
        crate::save_mob_state_cached(mob, self)
    }
    fn initialize(&mut self) {
        if !self.initialized {
            self.initialized = true;
            self.cooldown = random(2000) as u16;
        }
    }
    fn start(&mut self, animation: Animation) {
        self.animation = animation;
        self.frame = 0;
    }
    fn advance(&mut self) {
        if self.animation != Animation::None {
            self.frame += 1;
            if self.frame >= self.animation.duration() {
                self.start(Animation::None);
            }
        }
    }
    fn graze(&mut self) {
        self.feedings = self.feedings.saturating_add(1);
        if self.sheared && self.feedings >= 5 {
            self.sheared = false;
            self.feedings = 0;
        }
    }
    fn can_shear(&self, baby: bool) -> bool {
        !baby && !self.sheared
    }
    fn shear(&mut self) {
        self.sheared = true;
        self.feedings = 0;
    }
    fn natural_coat_melts(
        &self,
        wet: impl FnOnce() -> bool,
        burning: impl FnOnce() -> bool,
    ) -> bool {
        self.snowy && !self.permanent_snow && (wet() || burning())
    }
    fn check_snow(&mut self, snowing: bool, melts: bool) {
        self.snow_checked = true;
        if self.snowy {
            if !self.permanent_snow && (melts || !snowing) {
                self.snowy = false;
            }
        } else {
            self.snowy = snowing;
        }
    }
    fn reset_spar(&mut self) {
        self.charging = false;
        self.partner = None;
        self.cooldown = 1000 + random(2000) as u16;
    }
}
fn baby(mob: Entity<'_>) -> bool {
    mobs::require()
        .ok()
        .and_then(|m| m.age(mob))
        .is_some_and(|a| a < 0)
}
fn wet(mob: Entity<'_>) -> bool {
    mob.water_contact().is_some_and(|(water, _, _)| water)
}
fn pos(p: [f64; 3]) -> Pos {
    Pos::from_coords(p)
}
fn dist(a: [f64; 3], b: [f64; 3]) -> f64 {
    pack2_items::distance(a, b)
}
fn block_state(world: World<'_>, p: Pos) -> Option<String> {
    let mut state = [0];
    if !world.read(&[p], &mut state) {
        return None;
    }
    content::require().ok()?.describe_state(state[0])
}
fn grass(world: World<'_>, p: Pos) -> bool {
    block_state(world, p).is_some_and(|s| s.split('[').next() == Some("minecraft:grass_block"))
}
pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    grass(
        world,
        Pos {
            y: check.position.y - 1,
            ..check.position
        },
    ) && world
        .raw_brightness(check.position, 0)
        .is_some_and(|l| l > 8)
}
fn spawned(_: World<'_>, mob: Entity<'_>, _: u8, _: u64, claimed: bool) -> bool {
    if claimed
        && random(4) == 0
        && let Ok(m) = mobs::require()
    {
        m.set_age(mob, -24000);
    }
    let mut s = State::load(mob);
    s.initialize();
    s.save(mob)
}
fn death(_: World<'_>, mob: Entity<'_>) {
    if let Ok(loot) = mobs::require_loot() {
        loot.select_default(mob, "alexsmobs:entities/bison");
    }
}

fn identity(e: Entity<'_>) -> Option<Identity> {
    Some((e.id(), mobs::require().ok()?.uuid(e)?))
}
fn visible(world: World<'_>, mob: Entity<'_>, target: Entity<'_>) -> bool {
    let (Some(a), Some(b)) = (mob.view(), target.view()) else {
        return false;
    };
    let mut from = a.position;
    let mut to = b.position;
    from[1] += mob.eye_height().unwrap_or(1.785);
    to[1] += target.eye_height().unwrap_or(1.);
    world
        .raycast(from, to, Some(mob.id()))
        .is_some_and(|(block, _)| block.is_none())
}
fn valid_target(mob: Entity<'_>, e: Entity<'_>) -> bool {
    e.id() != mob.id()
        && e.flags() & entities::ENTITY_ALIVE != 0
        && !mobs::require().is_ok_and(|m| m.allied(mob, e) || matches!(m.game_mode(e), Some(1 | 3)))
        && mob_ai::require_goal_control().is_ok_and(|g| {
            g.target_predicates(mob, e.id()) & abi::native_target_predicate::CAN_ATTACK != 0
        })
}
fn select_target(world: World<'_>, mob: Entity<'_>, s: &mut State) {
    let (Ok(ai), Ok(es), Ok(m), Some(v)) = (
        mob_ai::require(),
        entities::require(),
        mobs::require(),
        mob.view(),
    ) else {
        return;
    };
    if let Some((id, hit)) = ai.last_hurt_by(mob)
        && s.last_hit != Some(hit)
    {
        s.last_hit = Some(hit);
        let attacker = es
            .with_entity(world, id, |e| {
                valid_target(mob, e).then(|| identity(e)).flatten()
            })
            .flatten();
        if let Some(attacker) = attacker {
            if baby(mob) {
                // HurtByTargetNotBaby alerts nearby adults and clears the calf's own target.
                for other in es.entities_matching(
                    world,
                    [
                        v.position[0] - 32.,
                        v.position[1] - 10.,
                        v.position[2] - 32.,
                    ],
                    [
                        v.position[0] + 32.,
                        v.position[1] + 10.,
                        v.position[2] + 32.,
                    ],
                    mob.id(),
                    moddedmc_api::entities::ENTITY_HANGING
                        | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
                ) {
                    es.with_entity(world, other, |e| {
                        if m.kind(e) == Some(KIND) && !baby(e) && ai.target(e).is_none() {
                            let mut other_state = State::load(e);
                            other_state.target = Some(attacker);
                            other_state.retaliation = true;
                            if other_state.save(e) {
                                ai.set_target(world, e, Some(id));
                            }
                        }
                    });
                }
            } else {
                s.target = Some(attacker);
                s.retaliation = true;
            }
        }
    }
    if baby(mob) {
        s.target = None;
    }
    if let Some((id, uuid)) = s.target {
        let range = if s.retaliation { 32. } else { 3. };
        let keep = es
            .with_entity(world, id, |e| {
                identity(e) == Some((id, uuid))
                    && valid_target(mob, e)
                    && e.view()
                        .is_some_and(|t| dist(v.position, t.position) <= range)
            })
            .unwrap_or(false);
        if keep {
            ai.set_target(world, mob, Some(id));
            return;
        }
    }
    s.target = None;
    s.retaliation = false;
    if !baby(mob) && m.is_in_love(mob) != Some(true) && random(80) == 0 {
        let mut closest = 3.;
        for id in es.players(world) {
            if let Some(Some((d, target))) = es.with_entity(world, id, |e| {
                if !valid_target(mob, e) || !visible(world, mob, e) {
                    return None;
                }
                Some((dist(v.position, e.view()?.position), identity(e)?))
            }) && d <= closest
            {
                closest = d;
                s.target = Some(target);
            }
        }
    }
    ai.set_target(world, mob, s.target.map(|(id, _)| id));
}

fn launch_motion(motion: [f64; 3], yaw: f32, resistance: f64, charging: bool) -> [f64; 3] {
    let strength = if charging { 4. } else { 0.6 } * (1. - resistance.clamp(0., 1.));
    let yaw = f64::from(yaw).to_radians();
    [
        motion[0] - yaw.sin() * strength,
        if charging { 1. } else { 0.5 },
        motion[2] + yaw.cos() * strength,
    ]
}
fn attack_damage(base: f32, wolf: bool, charging: bool) -> f32 {
    (if wolf { 2. } else { base }) + if charging { 3. } else { 0. }
}
fn strike(world: World<'_>, mob: Entity<'_>, target: Entity<'_>, s: &mut State) {
    let (Some(v), Some(t)) = (mob.view(), target.view()) else {
        return;
    };
    if s.animation != Animation::Attack
        || s.frame <= 8
        || dist(v.position, t.position) >= WIDTH + 1.
        || !visible(world, mob, target)
    {
        return;
    }
    let charge = s.charging;
    target.change(&EntityChange {
        mask: entities::SET_MOTION | entities::SET_ON_GROUND,
        motion: launch_motion(
            v.motion,
            v.yaw,
            target
                .attribute_value("minecraft:knockback_resistance")
                .unwrap_or(0.),
            charge,
        ),
        on_ground: false,
        ..Default::default()
    });
    s.charging = false;
    target.hurt_by(
        mob.id(),
        "minecraft:mob_attack",
        attack_damage(
            // EntityBison reads the base, not the value after effects or equipment.
            mobs::require_lifecycle()
                .ok()
                .and_then(|l| l.attribute_base(mob, "minecraft:attack_damage"))
                .unwrap_or(8.) as f32,
            mobs::require()
                .is_ok_and(|m| super::mob_type::logical_kind(m, target) == "minecraft:wolf"),
            charge,
        ),
    );
}
fn valid_spar(mob: Entity<'_>, s: &State) -> bool {
    !baby(mob)
        && mob.flags() & entities::ENTITY_ALIVE != 0
        && !wet(mob)
        && s.initialized
        && s.cooldown == 0
}
fn partner_valid(world: World<'_>, mob: Entity<'_>, s: &State) -> bool {
    let Some((id, uuid)) = s.partner else {
        return false;
    };
    entities::require().is_ok_and(|es| {
        es.with_entity(world, id, |e| {
            e.id() != mob.id()
                && identity(e) == Some((id, uuid))
                && mobs::require().is_ok_and(|m| m.kind(e) == Some(KIND))
                && valid_spar(e, &State::load(e))
        })
        .unwrap_or(false)
    })
}
fn find_partner(world: World<'_>, mob: Entity<'_>, s: &mut State) -> bool {
    if !valid_spar(mob, s) {
        return false;
    }
    if partner_valid(world, mob, s) {
        return true;
    }
    s.partner = None;
    if random(100) != 0 {
        return false;
    }
    let (Ok(es), Ok(m), Some(v), Some(me)) = (
        entities::require(),
        mobs::require(),
        mob.view(),
        identity(mob),
    ) else {
        return false;
    };
    let mut farthest = 0.;
    for id in es.entities_matching(
        world,
        v.position.map(|p| p - 15.),
        v.position.map(|p| p + 15.),
        mob.id(),
        moddedmc_api::entities::ENTITY_HANGING
            | moddedmc_api::entities::ENTITY_PUSH_IGNORED
            | moddedmc_api::abi::ENTITY_NON_LIVING
            | moddedmc_api::abi::ENTITY_IS_PLAYER,
    ) {
        if let Some(Some((d, partner))) = es.with_entity(world, id, |e| {
            let other = State::load(e);
            if m.kind(e) != Some(KIND) || !valid_spar(e, &other) || other.partner.is_some() {
                return None;
            }
            Some((dist(v.position, e.view()?.position), identity(e)?))
        }) && d > farthest
        {
            farthest = d;
            s.partner = Some(partner);
        }
    }
    let Some((id, _)) = s.partner else {
        return false;
    };
    es.with_entity(world, id, |e| {
        let mut other = State::load(e);
        other.partner = Some(me);
        other.save(e)
    })
    .unwrap_or(false)
}
fn jostle_motion(motion: [f64; 3], position: [f64; 3], from: [f64; 3], strength: f64) -> [f64; 3] {
    let dx = position[0] - from[0];
    let dz = position[2] - from[2];
    let d = dx.hypot(dz);
    let scale = if d < 1e-4 { 0. } else { strength / d };
    [
        motion[0] / 2. + dx * scale,
        0.3,
        motion[2] / 2. + dz * scale,
    ]
}
fn jostle(e: Entity<'_>, from: [f64; 3], strength: f64) -> bool {
    let Some(v) = e.view() else { return false };
    if !v.on_ground {
        return false;
    }
    e.change(&EntityChange {
        mask: entities::SET_MOTION,
        motion: jostle_motion(v.motion, v.position, from, strength),
        ..Default::default()
    });
    true
}
pub fn owns(key: u64) -> bool {
    matches!(key, TARGET | MELEE | SPAR)
}
pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let mut s = State::load(mob);
    if key == TARGET {
        if phase == goal_phase::TICK {
            select_target(world, mob, &mut s);
            s.save(mob);
        }
        return matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE);
    }
    let (Ok(ai), Ok(es), Some(v)) = (mob_ai::require(), entities::require(), mob.view()) else {
        return false;
    };
    if phase == goal_phase::STOP {
        ai.stop(mob);
        if key == SPAR {
            s.partner = None;
            s.charging = false;
            s.save(mob);
        }
        return false;
    }
    if key == SPAR {
        if phase == goal_phase::CAN_START {
            let yes = find_partner(world, mob, &mut s);
            s.save(mob);
            return yes;
        }
        if !valid_spar(mob, &s) || !partner_valid(world, mob, &s) {
            return false;
        }
        if phase == goal_phase::TICK
            && let Some((id, _)) = s.partner
        {
            es.with_entity(world, id, |e| {
                let Some(t) = e.view() else { return };
                ai.look_at(mob, t.position);
                if !s.charging {
                    if s.animation == Animation::None
                        || (s.animation == Animation::Prepare && s.frame > 35)
                    {
                        s.charging = true;
                    }
                } else {
                    ai.walk_to(mob, t.position, 1.);
                    if visible(world, mob, e) {
                        let d = dist(v.position, t.position);
                        if d < WIDTH + 1. && s.animation == Animation::Attack {
                            if s.frame > 8 {
                                let a = jostle(mob, t.position, 0.2);
                                let b = jostle(e, v.position, 0.9);
                                if a || b {
                                    s.reset_spar();
                                }
                            }
                        } else if d < WIDTH + 3. && s.animation != Animation::Attack {
                            s.start(Animation::Attack);
                        }
                    }
                }
            });
            s.save(mob);
        }
        return true;
    }
    let Some(id) = ai.target(mob) else {
        return false;
    };
    if baby(mob) {
        return false;
    }
    es.with_entity(world, id, |e| {
        if !valid_target(mob, e) {
            return false;
        }
        if phase == goal_phase::TICK
            && let Some(t) = e.view()
        {
            let d = dist(v.position, t.position);
            ai.look_at(mob, t.position);
            if d >= WIDTH + 3. && !s.charging {
                if s.animation == Animation::None {
                    s.start(Animation::Prepare);
                }
                if s.animation == Animation::Prepare {
                    ai.stop(mob);
                    if s.frame > 30 {
                        s.charging = true;
                    }
                }
            } else {
                ai.walk_to(mob, t.position, 1.);
                if s.animation == Animation::None && d < WIDTH + 1. {
                    s.start(Animation::Attack);
                }
            }
            s.save(mob);
        }
        true
    })
    .unwrap_or(false)
}

fn snow_layer(state: &str) -> bool {
    matches!(state, "minecraft:snow" | "minecraft:snow[layers=1]")
}
fn snowing_at(world: World<'_>, p: Pos) -> bool {
    world.snowing_at(p) == Some(true)
}
fn clear_snow(world: World<'_>, mob: Entity<'_>, s: &mut State) {
    if s.snow_break > 0 {
        s.snow_break -= 1;
        return;
    }
    let (Ok(m), Some(b), Some(v)) = (mobs::require(), mob.body(), mob.view()) else {
        return;
    };
    if m.boolean_gamerule(world, "minecraft:mob_griefing") != Some(true) {
        return;
    }
    let mut motion = v.motion;
    let mut broke = false;
    for x in b.min[0].round() as i32..=b.max[0].round() as i32 {
        for y in (b.min[1].round() as i32 - 1)..=(b.max[1].round() as i32 + 1).min(127) {
            for z in b.min[2].round() as i32..=b.max[2].round() as i32 {
                let p = Pos { x, y, z };
                if block_state(world, p).is_some_and(|s| snow_layer(&s)) && world.destroy(p, true) {
                    broke = true;
                    motion[0] *= 0.6;
                    motion[2] *= 0.6;
                }
            }
        }
    }
    if broke {
        mob.change(&EntityChange {
            mask: entities::SET_MOTION,
            motion,
            ..Default::default()
        });
        s.snow_break = if s.charging && s.target.is_some() {
            2
        } else {
            20
        };
    }
}
fn coat_keys(sheared: bool, snowy: bool, calf: bool) -> (&'static str, &'static str) {
    let variant = if calf {
        "calf"
    } else if sheared {
        "sheared"
    } else {
        "base"
    };
    let overlay = match (snowy, calf) {
        (true, true) => "calf_snowy",
        (true, false) => "snowy",
        _ => "",
    };
    (variant, overlay)
}

fn publish_visual(world: World<'_>, mob: Entity<'_>, state: &State) {
    let calf = baby(mob);
    let (variant, overlay) = coat_keys(state.sheared, state.snowy, calf);
    let pose = match (state.animation, calf) {
        (Animation::Eat, true) => "calf_eat",
        (Animation::Eat, false) => "eat",
        (Animation::Prepare, false) => "prepare_charge",
        (Animation::Attack, false) => "attack",
        _ => "",
    };
    if let Ok(p) = mobs::require_presentation() {
        super::mammal_rigs::publish(p, world, mob, pose, variant, false);
    }
    if let Ok(client) = moddedmc_api::client_presentation::require() {
        client.set_mob_overlay(world, mob, overlay);
    }
}

pub fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(ai), Ok(es), Some(v)) = (mob_ai::require(), entities::require(), mob.view()) else {
        return;
    };
    let mut s = State::load(mob);
    s.initialize();
    if mob.age() == Some(1) && s.charged_speed_applied {
        // The release saves the ordinary attribute but not the charge, target, or
        // its hasChargedSpeed latch. A freshly spawned actor cannot already have
        // completed a previous charge-speed write before this first lifecycle tick.
        s.charging = false;
        s.charged_speed_applied = false;
        s.partner = None;
        s.target = None;
        s.retaliation = false;
        s.last_hit = None;
        s.start(Animation::None);
        ai.set_target(world, mob, None);
    }
    mob.set_step_height(1.1);
    if mob.age() == Some(1)
        && let Ok(g) = mob_ai::require_goal_control()
    {
        for (kind, priority, speed, target) in [
            (native::SWIM, 0, 1., ""),
            (native::FOLLOW_PARENT, 5, 1.1, ""),
            (native::LOOK_AT_ENTITY, 7, 15., "minecraft:player"),
            (native::LOOK_AROUND, 7, 1., ""),
        ] {
            g.add(mob, kind, priority, speed, target);
        }
    }
    s.cooldown = s.cooldown.saturating_sub(1);
    if wet(mob) || (ai.target(mob).is_none() && !partner_valid(world, mob, &s)) {
        s.charging = false;
    }
    if let Some(id) = ai.target(mob) {
        es.with_entity(world, id, |e| strike(world, mob, e, &mut s));
    }
    let p = pos(v.position);
    let below = Pos { y: p.y - 1, ..p };
    if s.animation == Animation::None
        && ai.target(mob).is_none()
        && v.motion.iter().map(|x| x * x).sum::<f64>() < 0.05
        && random(600) == 0
        && grass(world, below)
    {
        s.start(Animation::Eat);
    }
    if s.animation == Animation::Eat
        && s.frame == 30
        && grass(world, below)
        && let Some(dirt) = content::require()
            .ok()
            .and_then(|c| c.state("minecraft:dirt"))
        && world.write(&[abi::BlockUpdate {
            position: below,
            state: dirt,
            flags: abi::UPDATE_CLIENTS,
        }]) == 1
    {
        s.graze();
    }
    // In 1.22.9 snowTimer is set but never decremented; check once per entity load.
    if !s.snow_checked || mob.age() == Some(1) {
        let snow_pos = if s.snowy { Pos { y: p.y + 1, ..p } } else { p };
        // Fire is read only when rechecking an existing, naturally accumulated coat.
        let melts = s.natural_coat_melts(|| wet(mob), || super::burning(mob));
        s.check_snow(snowing_at(world, snow_pos), melts);
    }
    if s.charging != s.charged_speed_applied
        && let Ok(health) = mobs::require_health()
        && health.set_attribute(
            mob,
            "minecraft:movement_speed",
            if s.charging { 0.65_f32 as f64 } else { 0.25 },
        )
    {
        s.charged_speed_applied = s.charging;
    }
    clear_snow(world, mob, &mut s);
    publish_visual(world, mob, &s);
    s.advance();
    s.save(mob);
}

pub fn interact(click: &mut UseMob<'_>) -> UseResult {
    let (Some(mob), Some(player), Ok(m), Some(raw)) =
        (click.mob, click.player, mobs::require(), click.stack.read())
    else {
        return UseResult::Pass;
    };
    let item = pack2_items::item(&raw).unwrap_or_default();
    if pack2_items::tagged(FOOD, &item) {
        return if m.feed_breeding(mob, player, &mut click.stack) {
            UseResult::Success
        } else {
            UseResult::Pass
        };
    }
    let mut s = State::load(mob);
    let (Ok(st), Some(v)) = (stacks::require(), mob.view()) else {
        return UseResult::Pass;
    };
    let shovel = tags::require().is_ok_and(|t| t.contains("item", "minecraft:shovels", &item));
    let sound = if item == "minecraft:shears" && s.can_shear(baby(mob)) {
        let stack = super::MobNbt::from([
            (
                "id".into(),
                fastnbt::Value::String("alexsmobs:bison_fur".into()),
            ),
            ("count".into(), fastnbt::Value::Int(2 + random(2) as i32)),
        ]);
        let Ok(bytes) = fastnbt::to_bytes(&stack) else {
            return UseResult::Fail;
        };
        let old_feedings = s.feedings;
        s.shear();
        if !s.save(mob) {
            return UseResult::Fail;
        }
        if st.spawn(click.world, v.position, [0.; 3], &bytes).is_none() {
            s.sheared = false;
            s.feedings = old_feedings;
            s.save(mob);
            return UseResult::Fail;
        }
        "minecraft:entity.sheep.shear"
    } else if item == "minecraft:snow" && !s.snowy {
        s.snowy = true;
        s.permanent_snow = true;
        if !s.save(mob) {
            return UseResult::Fail;
        }
        if !click.creative {
            click.stack.shrink(1);
        }
        "minecraft:block.snow.place"
    } else if shovel && s.snowy {
        s.snowy = false;
        s.permanent_snow = false;
        if !s.save(mob) {
            return UseResult::Fail;
        }
        "minecraft:block.snow.break"
    } else if item == "minecraft:bucket" {
        // The cow carrier must not make bison milkable.
        return UseResult::Fail;
    } else {
        return UseResult::Pass;
    };
    publish_visual(click.world, mob, &s);
    if !click.creative
        && item != "minecraft:snow"
        && let Some(worn) = st.damage(&raw, 1)
    {
        if worn.is_empty() {
            click.stack.shrink(1);
        } else {
            click.stack.write(&worn);
        }
    }
    if let Ok(fx) = effects::require() {
        fx.play_sound(click.world, v.position, sound, 0, 1., 1.);
        fx.emit_game_event(
            click.world,
            "minecraft:entity_interact",
            v.position,
            Some(mob.id()),
        );
    }
    UseResult::Success
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    content::require()?.require_extension(WorldExtension::WeatherState)?;
    content::require()?.require_extension(WorldExtension::Surface)?;
    mobs::require_loot()?.require_select_default()?;
    mobs::require_health()?.require_attributes()?;
    stacks::require()?.require_damage()?;
    effects::require()?.require_mob_sounds()?;
    effects::require()?.require_game_events()?;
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
                ("minecraft:max_health", 40.),
                ("minecraft:attack_damage", 8.),
                ("minecraft:follow_range", 32.),
                ("minecraft:movement_speed", 0.25),
                ("minecraft:attack_knockback", 2.),
            ],
        },
    )?;
    entities::require().map_err(missing)?.mob_geometry(
        reg,
        KIND,
        [WIDTH as f32, 2.1, 2.1 * 0.85],
        false,
        "",
    )?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: BIOMES,
            category: SpawnCategory::Creature,
            weight: 9,
            min_count: 6,
            max_count: 10,
            location: SpawnLocation::OnGround,
            carrier_rules: false,
        },
        super::spawn_rule,
    )?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, KIND)?;
    for (key, priority, controls) in [
        (TARGET, 1, goal_control::TARGET),
        (MELEE, 1, goal_control::MOVE | goal_control::LOOK),
        (SPAR, 6, goal_control::MOVE | goal_control::LOOK),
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
    m.on_death(reg, KIND, death)?;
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
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "alexsmobs:bison_idle",
        "alexsmobs:bison_hurt",
        "alexsmobs:bison_hurt",
        "minecraft:entity.cow.step",
    )
}

#[cfg(test)]
mod tests {
    use super::{State, coat_keys};

    #[test]
    fn calf_geometry_wins_over_shearing_and_snow_is_a_second_material() {
        assert_eq!(coat_keys(false, false, false), ("base", ""));
        assert_eq!(coat_keys(true, false, false), ("sheared", ""));
        assert_eq!(coat_keys(true, true, false), ("sheared", "snowy"));
        assert_eq!(coat_keys(false, true, true), ("calf", "calf_snowy"));
        assert_eq!(coat_keys(true, false, true), ("calf", ""));
        assert_eq!(coat_keys(true, true, true), ("calf", "calf_snowy"));
    }

    #[test]
    fn existing_natural_coat_can_melt_from_wetness_or_positive_fire_ticks() {
        let mut state = State {
            snowy: true,
            ..State::default()
        };
        assert!(state.natural_coat_melts(|| true, || panic!("already wet")));
        assert!(state.natural_coat_melts(|| false, || true));
        assert!(!state.natural_coat_melts(|| false, || false));
        state.check_snow(true, false);
        assert!(state.snowy);
        state.check_snow(true, true);
        assert!(!state.snowy);
        assert!(state.snow_checked);
        state.snowy = true;
        state.check_snow(false, false);
        assert!(!state.snowy);
    }

    #[test]
    fn permanent_or_not_yet_accumulated_coats_do_not_query_fire_for_melting() {
        let mut state = State {
            snowy: true,
            permanent_snow: true,
            ..State::default()
        };
        let no_query = || -> bool { panic!("not an existing natural coat") };
        assert!(!state.natural_coat_melts(no_query, no_query));
        state.check_snow(false, true);
        assert!(state.snowy);
        let mut fresh = State::default();
        assert!(!fresh.natural_coat_melts(no_query, no_query));
        fresh.check_snow(true, false);
        assert!(fresh.snowy);
    }
}
