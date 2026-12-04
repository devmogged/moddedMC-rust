//! Spectre flight and soul-heart temptation, from Alex's Mobs 1.22.9.
use super::{pack2_items as items, random};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, World, WorldExtension},
    effects,
    entities::{self, Entity},
    interaction::{self, UseMob, UseResult},
    mob_ai::{self, Goal, goal_control, goal_phase},
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnLocation},
    stacks, tags,
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:spectre";
pub const TEMPT: u64 = 0x5350_0001;
pub const FLY: u64 = 0x5350_0002;
const HEART: &str = "alexsmobs:soul_heart";
const LEAD: &str = "minecraft:lead";
const BIOMES: &[&str] = &[
    "minecraft:end_highlands",
    "minecraft:end_midlands",
    "minecraft:end_barrens",
    "minecraft:small_end_islands",
];

#[derive(Clone, Debug, Serialize, Deserialize)]
struct State {
    direction: u8,
    clockwise: bool,
    radius: f64,
    island: bool,
    island_check: u16,
    circling: u16,
    target: Option<[f64; 3]>,
    wanted: Option<[f64; 3]>,
    tempt_delay: u16,
    holder: Option<[u8; 16]>,
    holder_missing: u16,
}
impl Default for State {
    fn default() -> Self {
        Self {
            direction: 2 + random(3) as u8,
            clockwise: false,
            radius: 14.,
            island: false,
            island_check: 20,
            circling: 0,
            target: None,
            wanted: None,
            tempt_delay: 0,
            holder: None,
            holder_missing: 0,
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
        serde_json::to_vec(self)
            .ok()
            .is_some_and(|b| mobs::require().is_ok_and(|m| m.set_state(mob, &b)))
    }
    fn reset_flight(&mut self) {
        self.island = false;
        self.island_check = 0;
        self.radius = 5. + random(10) as f64;
        self.circling = 0;
        self.clockwise = random(2) == 0;
        self.target = None;
    }
    fn tick_island(&mut self, height: Option<i32>) {
        if self.island_check == 0 {
            self.island_check = 20;
            if self.circling == 0 {
                self.island = height.is_some_and(|y| y > 2);
                if self.island {
                    self.direction = 2 + random(3) as u8;
                }
            }
        } else {
            self.island_check -= 1;
        }
        if self.island {
            self.circling += 1;
            if self.circling > 100 {
                self.island = false;
                self.island_check = 1200;
            }
        } else {
            self.circling = self.circling.saturating_sub(1);
        }
    }
}

fn delta(from: [f64; 3], to: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| to[i] - from[i])
}
fn length(v: [f64; 3]) -> f64 {
    v.iter().map(|x| x * x).sum::<f64>().sqrt()
}
fn distance2(a: [f64; 3], b: [f64; 3]) -> f64 {
    delta(a, b).iter().map(|x| x * x).sum()
}
fn pos(at: [f64; 3]) -> Pos {
    Pos {
        x: at[0].floor() as i32,
        y: at[1].floor() as i32,
        z: at[2].floor() as i32,
    }
}
fn center(p: Pos) -> [f64; 3] {
    [
        f64::from(p.x) + 0.5,
        f64::from(p.y) + 0.5,
        f64::from(p.z) + 0.5,
    ]
}
fn cardinal(direction: u8) -> [i32; 2] {
    match direction {
        3 => [0, 1],
        4 => [-1, 0],
        5 => [1, 0],
        _ => [0, -1],
    }
}
fn forward_height(surface: i32, roll: i32) -> i32 {
    if surface < 15 {
        70 + roll % 2
    } else {
        surface + 10 + roll % 10
    }
}
fn surface(world: World<'_>, p: Pos) -> Option<i32> {
    world.surface_height(p.x, p.z, abi::heightmap::MOTION_BLOCKING_NO_LEAVES)
}
fn forward(world: World<'_>, p: Pos, direction: u8) -> Option<[f64; 3]> {
    let [dx, dz] = cardinal(direction);
    let mut target = Pos {
        x: p.x + dx * 15,
        z: p.z + dz * 15,
        ..p
    };
    let height = surface(world, target)?;
    target.y = forward_height(height, random(if height < 15 { 2 } else { 10 }) as i32);
    Some(center(target))
}
fn flight_target(world: World<'_>, p: Pos, s: &mut State) -> Option<[f64; 3]> {
    if s.island {
        let height = surface(world, p)?;
        if height >= 3 {
            let angle =
                f64::from(s.circling) * 3_f64.to_radians() * if s.clockwise { -1. } else { 1. };
            return Some(center(Pos {
                x: (f64::from(p.x) + s.radius * angle.sin()) as i32,
                y: (height + 10).min(p.y + random(3) as i32),
                z: (f64::from(p.z) + s.radius * angle.cos()) as i32,
            }));
        }
        s.island = false;
    }
    forward(world, p, s.direction)
}
fn flight_motion(motion: [f64; 3], offset: [f64; 3]) -> ([f64; 3], bool) {
    let distance = length(offset);
    if distance < 0.3 {
        (motion.map(|v| v * 0.5), true)
    } else {
        (
            std::array::from_fn(|i| motion[i] + offset[i] * 0.05 / distance),
            false,
        )
    }
}
fn elastic(motion: [f64; 3], offset: [f64; 3], threshold: f64) -> [f64; 3] {
    let distance = length(offset);
    if distance <= threshold {
        return motion;
    }
    std::array::from_fn(|i| {
        let unit = offset[i] / distance;
        motion[i] + (unit * unit * 0.4).copysign(unit)
    })
}
fn holder_motion(motion: [f64; 3], offset: [f64; 3]) -> [f64; 3] {
    let mut motion = elastic(motion, offset, 10.);
    if motion[1] < 0. {
        motion[1] *= f64::from(0.7_f32);
    }
    motion
}
fn spectre_leash_motion(motion: [f64; 3], offset: [f64; 3], holder_riding: bool) -> [f64; 3] {
    if holder_riding {
        motion
    } else {
        elastic(motion, offset, 30.)
    }
}
fn orient(mob: Entity<'_>, motion: [f64; 3]) {
    let yaw = -motion[0].atan2(motion[2]).to_degrees() as f32;
    mob.change(&abi::EntityChange {
        mask: abi::SET_MOTION | abi::SET_YAW | abi::SET_BODY_YAW,
        motion,
        yaw,
        body_yaw: yaw,
        ..Default::default()
    });
}

// shortcut: the native leash interface only accepts interaction actors, not living
// mod mobs. Keep a persistent lead/holder in the mod until the host exposes
// native mob leash control (including suppression of the 12-block snap).
fn lead_bytes() -> Option<Vec<u8>> {
    fastnbt::to_bytes(&super::MobNbt::from([
        ("id".into(), fastnbt::Value::String(LEAD.into())),
        ("count".into(), fastnbt::Value::Int(1)),
    ]))
    .ok()
}
fn release(world: World<'_>, mob: Entity<'_>, s: &mut State) -> bool {
    if s.holder.is_none() {
        return false;
    }
    let (Some(v), Ok(stacks), Some(lead)) = (mob.view(), stacks::require(), lead_bytes()) else {
        return false;
    };
    let old = s.holder.take();
    s.holder_missing = 0;
    if !s.save(mob) {
        s.holder = old;
        return false;
    }
    if stacks.spawn(world, v.position, [0.; 3], &lead).is_none() {
        s.holder = old;
        s.save(mob);
        return false;
    }
    true
}
pub(super) fn death(world: World<'_>, mob: Entity<'_>) {
    release(world, mob, &mut State::load(mob));
}
pub(super) fn interact(click: &mut UseMob<'_>) -> UseResult {
    let (Some(mob), Some(player), Ok(m)) = (click.mob, click.player, mobs::require()) else {
        return UseResult::Pass;
    };
    let Some(uuid) = m.uuid(player) else {
        return UseResult::Pass;
    };
    let mut s = State::load(mob);
    if s.holder == Some(uuid) {
        return if release(click.world, mob, &mut s) {
            UseResult::Success
        } else {
            UseResult::Fail
        };
    }
    let item = click.stack.read().and_then(|b| items::item(&b));
    if item.as_deref() == Some(LEAD) && click.stack.count() > 0 {
        if s.holder.is_some() {
            return UseResult::Fail;
        }
        s.holder = Some(uuid);
        s.holder_missing = 0;
        if !s.save(mob) {
            return UseResult::Fail;
        }
        if !click.creative {
            click.stack.shrink(1);
        }
        return UseResult::Success;
    }
    // Do not let the chicken carrier enter its vanilla breeding interaction.
    if item.as_deref().is_some_and(|id| {
        tags::require().is_ok_and(|t| t.contains("item", "minecraft:chicken_food", id))
    }) {
        return UseResult::Fail;
    }
    UseResult::Pass
}
fn carry(world: World<'_>, mob: Entity<'_>, s: &mut State, motion: &mut [f64; 3], at: [f64; 3]) {
    let (Some(uuid), Ok(api), Ok(m)) = (s.holder, entities::require(), mobs::require()) else {
        return;
    };
    let holder = api.players(world).into_iter().find_map(|id| {
        api.with_entity(world, id, |e| {
            if m.uuid(e) != Some(uuid) {
                return None;
            }
            let v = e.view()?;
            if e.flags() & abi::ENTITY_ALIVE == 0 {
                return Some(false);
            }
            *motion = spectre_leash_motion(*motion, delta(at, v.position), e.vehicle().is_some());
            e.reset_fall_distance();
            e.change(&abi::EntityChange {
                mask: abi::SET_MOTION,
                motion: holder_motion(v.motion, delta(v.position, at)),
                ..Default::default()
            });
            Some(e.flags() & abi::ENTITY_SNEAKING == 0)
        })
        .flatten()
    });
    match holder {
        Some(true) => s.holder_missing = 0,
        Some(false) => {
            release(world, mob, s);
        }
        None => {
            s.holder_missing = s.holder_missing.saturating_add(1);
            if s.holder_missing >= 100 {
                release(world, mob, s);
            }
        }
    }
}
pub(super) fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(m), Some(v)) = (mobs::require(), mob.view()) else {
        return;
    };
    let mut s = State::load(mob);
    m.set_no_gravity(mob, true);
    mob.reset_fall_distance();
    let mut motion = v.motion;
    if let Some(wanted) = s.wanted {
        let (next, arrived) = flight_motion(motion, delta(v.position, wanted));
        motion = next;
        if arrived {
            s.wanted = None;
        }
    }
    carry(world, mob, &mut s, &mut motion, v.position);
    // shortcut: the living-mob SDK exposes gravity and velocity, but not
    // Entity.noPhysics; the carrier still collides with terrain.
    orient(mob, motion);
    s.save(mob);
}

// The source checks only the nearest eligible player, even if a more distant
// player holds a soul heart; line of sight and invisibility are ignored.
fn lure(world: World<'_>, mob: Entity<'_>, s: &State) -> Option<([f64; 3], [f64; 3])> {
    let (Ok(api), Ok(m), Some(v)) = (entities::require(), mobs::require(), mob.view()) else {
        return None;
    };
    let (_, id) = api
        .players(world)
        .into_iter()
        .filter_map(|id| {
            api.with_entity(world, id, |e| {
                if e.flags() & abi::ENTITY_ALIVE == 0 || m.game_mode(e) == Some(3) {
                    return None;
                }
                let d = distance2(v.position, e.view()?.position);
                (d <= 64. * 64.).then_some((d, id))
            })
            .flatten()
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))?;
    api.with_entity(world, id, |e| {
        if s.holder.is_some() && m.uuid(e) == s.holder {
            return None;
        }
        let held = [e.player_selected_slot(), Some(40)]
            .into_iter()
            .flatten()
            .any(|slot| e.player_inventory_item(slot).as_deref() == Some(HEART));
        if !held {
            return None;
        }
        let feet = e.view()?.position;
        let mut eyes = feet;
        eyes[1] += e.eye_height().unwrap_or(1.62);
        Some((feet, eyes))
    })
    .flatten()
}
pub fn owns(key: u64) -> bool {
    matches!(key, TEMPT | FLY)
}
pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(ai), Some(v)) = (mob_ai::require(), mob.view()) else {
        return false;
    };
    let mut s = State::load(mob);
    match (key, phase) {
        (TEMPT, goal_phase::CAN_START | goal_phase::CONTINUE) => {
            if s.tempt_delay > 0 {
                s.tempt_delay -= 1;
                s.save(mob);
                return false;
            }
            return lure(world, mob, &s).is_some();
        }
        (TEMPT, goal_phase::TICK) => {
            if let Some((feet, eyes)) = lure(world, mob, &s) {
                ai.look_at(mob, eyes);
                if distance2(v.position, feet) < 6.25 {
                    ai.stop(mob);
                } else {
                    s.wanted = Some(eyes);
                }
            }
        }
        (TEMPT, goal_phase::STOP) => {
            s.tempt_delay = 100;
        }
        (FLY, goal_phase::CAN_START) => {
            if s.wanted.is_some() && s.target.is_some() {
                return false;
            }
            s.clockwise = random(2) == 0;
            s.radius = 5. + random(10) as f64;
            s.target = flight_target(world, pos(v.position), &mut s);
            s.wanted = s.target;
            return s.save(mob);
        }
        // The higher-priority MOVE goal interrupts this one when tempted. No
        // saved running-goal bit is needed (it would strand reloaded mobs).
        (FLY, goal_phase::CONTINUE) => return true,
        (FLY, goal_phase::TICK) => {
            let p = pos(v.position);
            let height = if s.island_check == 0 && s.circling == 0 {
                surface(world, p)
            } else {
                None
            };
            s.tick_island(height);
            if s.target.is_none() {
                s.target = flight_target(world, p, &mut s);
            }
            if let Some(target) = s.target {
                s.wanted = Some(target);
                if distance2(v.position, target) < 5.5 {
                    s.target = None;
                }
            }
        }
        (FLY, goal_phase::STOP) => s.reset_flight(),
        _ => {}
    }
    s.save(mob);
    false
}

fn damage_allowed(damage: &str, creative: bool, bypass: bool) -> bool {
    creative || bypass || matches!(damage, "minecraft:magic" | "minecraft:out_of_world")
}
pub(super) fn hurt_allowed(world: World<'_>, damage: &str) -> bool {
    let creative = mob_ai::require()
        .ok()
        .and_then(|ai| ai.damage_source())
        .and_then(|(id, _)| {
            entities::require().ok()?.with_entity(world, id, |e| {
                mobs::require().ok().and_then(|m| m.game_mode(e)) == Some(1)
            })
        })
        .unwrap_or(false);
    let bypass = tags::require()
        .is_ok_and(|t| t.contains("damage_type", "minecraft:bypasses_invulnerability", damage))
        || damage == "minecraft:generic_kill";
    damage_allowed(damage, creative, bypass)
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    content::require()?.require_extension(WorldExtension::Surface)?;
    effects::require()?.require_mob_sounds()?;
    mobs::require_lifecycle()?;
    stacks::require()?;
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
            carrier: "minecraft:chicken",
            attributes: &[
                ("minecraft:max_health", 50.),
                ("minecraft:follow_range", 64.),
                ("minecraft:attack_damage", 2.),
                ("minecraft:movement_speed", 1.),
            ],
        },
    )?;
    for biome in BIOMES {
        m.add_spawn(
            reg,
            &Spawn {
                kind: KIND,
                biomes: biome,
                category: SpawnCategory::Creature,
                weight: 10,
                min_count: 1,
                max_count: 2,
                location: SpawnLocation::Unrestricted,
                carrier_rules: false,
            },
            super::spawn_rule,
        )?;
    }
    entities::require()
        .map_err(missing)?
        .mob_geometry(reg, KIND, [3.15, 0.8, 0.68], false, "")?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "alexsmobs:spectre_idle",
        "alexsmobs:spectre_hurt",
        "alexsmobs:spectre_hurt",
        "",
    )?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, KIND)?;
    ai.on_hurt(reg, KIND, super::hurt_veto)?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        KIND,
        mobs::carrier_behavior::EGG_LAYING | mobs::carrier_behavior::FLUTTER,
        Some(super::pack5::lifecycle_tick),
        None,
    )?;
    interaction::require()
        .map_err(missing)?
        .on_use_mob(reg, KIND, super::pack2::use_mob)?;
    m.on_death(reg, KIND, death)?;
    for (key, priority, controls) in [
        (TEMPT, 1, goal_control::MOVE | goal_control::LOOK),
        (FLY, 2, goal_control::MOVE),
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
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn riding_leash_holder_does_not_pull_spectre() {
        assert_eq!(spectre_leash_motion([0.; 3], [31., 0., 0.], true), [0.; 3]);
        assert_eq!(
            spectre_leash_motion([0.; 3], [31., 0., 0.], false),
            [0.4, 0., 0.]
        );
    }
    #[test]
    fn forward_flight_uses_source_directions_and_heights() {
        assert_eq!(cardinal(2), [0, -1]);
        assert_eq!(cardinal(3), [0, 1]);
        assert_eq!(cardinal(4), [-1, 0]);
        assert_eq!(forward_height(14, 1), 71);
        assert_eq!(forward_height(15, 9), 34);
        let (motion, arrived) = flight_motion([1., 0., 0.], [0., 0.2, 0.]);
        assert_eq!(motion, [0.5, 0., 0.]);
        assert!(arrived);
        assert_eq!(
            flight_motion([0.; 3], [0., 5., 0.]),
            ([0., 0.05, 0.], false)
        );
    }
    #[test]
    fn island_circling_timeout_and_delay() {
        let mut s = State {
            island: true,
            circling: 99,
            ..State::default()
        };
        s.tick_island(None);
        assert_eq!(s.circling, 100);
        s.tick_island(None);
        assert!(!s.island);
        assert_eq!(s.island_check, 1200);
        s.tick_island(None);
        assert_eq!(s.circling, 100);
        s.reset_flight();
        assert_eq!(s.island_check, 0);
        s.tick_island(Some(3));
        assert!(s.island);
        assert_eq!(s.circling, 1);
    }
    #[test]
    fn lead_pulls_only_beyond_release_thresholds() {
        assert_eq!(elastic([0.; 3], [30., 0., 0.], 30.), [0.; 3]);
        assert_eq!(elastic([0.; 3], [0., 0., -31.], 30.), [0., 0., -0.4]);
        assert_eq!(holder_motion([0.; 3], [0., 10., 0.]), [0.; 3]);
        assert_eq!(holder_motion([0.; 3], [0., 11., 0.]), [0., 0.4, 0.]);
        assert_eq!(
            holder_motion([0., -1., 0.], [0.; 3])[1],
            -f64::from(0.7_f32)
        );
        let s = State {
            holder: Some([42; 16]),
            tempt_delay: 100,
            ..State::default()
        };
        let restored: State = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
        assert_eq!(restored.holder, s.holder);
        assert_eq!(restored.tempt_delay, 100);
    }
    #[test]
    fn only_magic_void_creative_and_bypass_damage() {
        for damage in [
            "minecraft:fall",
            "minecraft:lava",
            "minecraft:player_attack",
            "minecraft:indirect_magic",
        ] {
            assert!(!damage_allowed(damage, false, false));
        }
        assert!(damage_allowed("minecraft:magic", false, false));
        assert!(damage_allowed("minecraft:out_of_world", false, false));
        assert!(damage_allowed("minecraft:player_attack", true, false));
        assert!(damage_allowed("minecraft:generic_kill", false, true));
    }
}
