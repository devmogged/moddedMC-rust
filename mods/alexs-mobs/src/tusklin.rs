//! Tusklin (Alex's Mobs 1.22.9).
use std::cell::Cell;

use super::random;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, World, WorldExtension},
    effects,
    entities::{self, EntitiesExtension, Entity, EntityChange},
    equipment::{self, Slot},
    interaction::{self, UseMob, UseResult},
    items::{self, Item},
    mob_ai::{self, Goal, MobAiExtension, goal_control, goal_phase, native_goal_kind as native},
    mobs::{self, Mob, MobsExtension, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    stacks, tags,
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:tusklin";
pub const TARGET: u64 = 63781;
pub const MELEE: u64 = 63782;
pub const RETALIATION: u64 = 63783;
const WIDTH: f64 = 2.2_f32 as f64;
const FOOD: &str = "alexsmobs:tusklin_foodstuffs";
const BREED: &str = "alexsmobs:tusklin_breedables";
const SHOES: &str = "alexsmobs:pigshoes";
// ItemPigshoes.java:15–24: enchantability 1, non-curse ARMOR_FEET enchantments.
const SHOE_ENCHANTMENTS: &[&str] = &[
    "minecraft:feather_falling",
    "minecraft:depth_strider",
    "minecraft:frost_walker",
    "minecraft:soul_speed",
];
const BIOMES: &str = "minecraft:ice_spikes|minecraft:snowy_plains|terralith:snowy_badlands|terralith:gravel_desert|biomesoplenty:snowblossom_grove";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
enum Animation {
    #[default]
    None,
    Fling,
    GoreLeft,
    GoreRight,
    Rut,
    Buck,
}
impl Animation {
    fn attack(roll: u64) -> Self {
        match roll {
            0 => Self::Fling,
            1 => Self::GoreLeft,
            _ => Self::GoreRight,
        }
    }
    fn length(self) -> u8 {
        match self {
            Self::None => 0,
            Self::Fling | Self::Buck => 15,
            Self::GoreLeft | Self::GoreRight => 25,
            Self::Rut => 26,
        }
    }
    fn strike(self, tick: u8) -> Option<(f64, f64)> {
        if tick != 6 {
            return None;
        }
        match self {
            Self::Fling => Some((0.9, 0.)),
            Self::GoreLeft => Some((0.5, -90.)),
            Self::GoreRight => Some((0.5, 90.)),
            _ => None,
        }
    }
}

type Target = (i32, [u8; 16]);

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    passive: u32,
    saddled: bool,
    shoes: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    shoe_stack: Option<Vec<u8>>,
    native_shoes: bool,
    walk_position: f64,
    walk_speed: f64,
    last_position: Option<[f64; 3]>,
    animation: Animation,
    tick: u8,
    fight_start: Option<[f64; 3]>,
    last_hit: Option<i32>,
    target: Option<Target>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pending_target: Option<Target>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pending_hit: Option<i32>,
    retaliation: bool,
    unseen: u8,
    riding: u16,
    conversion: u16,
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
    fn start(&mut self, animation: Animation) {
        self.animation = animation;
        self.tick = 0;
    }
    fn advance(&mut self) {
        if self.animation != Animation::None {
            self.tick += 1;
            if self.tick >= self.animation.length() {
                self.start(Animation::None);
            }
        }
    }
    fn max_ride(&self) -> u16 {
        if self.shoes { 160 } else { 60 }
    }
    fn launch_strength(&self) -> f64 {
        if self.shoes { 0.4 } else { 0.9 }
    }

    // EntityTusklin.java:241–246, 276–297, 320–341: keep the equipped stack.
    fn equip_shoes(&mut self, raw: &[u8]) -> bool {
        if self.shoes || super::pack2_items::item(raw).as_deref() != Some(SHOES) {
            return false;
        }
        let Ok(mut stack) = fastnbt::from_bytes::<super::MobNbt>(raw) else {
            return false;
        };
        stack.insert("count".into(), fastnbt::Value::Int(1));
        let Ok(bytes) = fastnbt::to_bytes(&stack) else {
            return false;
        };
        self.shoes = true;
        self.shoe_stack = Some(bytes);
        true
    }

    fn shoe_drop(&self) -> Option<Vec<u8>> {
        if !self.shoes {
            return None;
        }
        // Preserve old saves, which stored only the equipped flag.
        self.shoe_stack.clone().or_else(|| {
            fastnbt::to_bytes(&super::MobNbt::from([
                ("id".into(), fastnbt::Value::String(SHOES.into())),
                ("count".into(), fastnbt::Value::Int(1)),
            ]))
            .ok()
        })
    }
}
fn distance2(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum()
}

// EntityTusklin.java: positionRider and getPassengersRidingOffset.
fn rider_offset(height: f64, animation: Animation, frame: u8, walk: f64, speed: f64) -> [f64; 3] {
    let t = f64::from(frame);
    let radius = match animation {
        Animation::GoreLeft | Animation::GoreRight if frame <= 4 => 0.4 - t * 0.1,
        Animation::GoreLeft | Animation::GoreRight => 0.8 - (t - 4.).min(4.) * 0.1,
        Animation::Buck if frame < 5 => 0.4 - t * 0.1,
        Animation::Buck if frame < 10 => (t - 5.) * 0.1,
        _ => 0.4,
    };
    let lift = match animation {
        Animation::Fling if frame <= 3 => -t * 0.1,
        Animation::Fling => -0.3 + (t - 3.).clamp(0., 3.) * 0.1,
        Animation::Buck if frame < 5 => t * 0.16,
        Animation::Buck if frame < 10 => (0.8 - (t - 5.) * 0.2) * 0.8,
        _ => 0.,
    };
    [
        0.,
        height - 0.3 + ((walk * 0.7).sin() * speed * 0.1).abs() + lift,
        radius,
    ]
}

fn sync_shoes(mob: Entity<'_>, s: &mut State) {
    let Ok(eq) = equipment::require() else { return };
    let Some(armor) = eq.living_armor(mob) else {
        return;
    };
    if !s.native_shoes {
        if armor[3] == "minecraft:air"
            && let Some(bytes) = s.shoe_drop()
            && !eq.set_living_equipment(mob, Slot::Feet, Some(&bytes), true)
        {
            return;
        }
        s.native_shoes = true;
        if s.shoes && armor[3] == "minecraft:air" {
            return;
        }
    }
    s.shoes = armor[3] == SHOES;
    if !s.shoes {
        s.shoe_stack = None;
    } else if s.shoe_stack.is_none() {
        // Native equipment can be installed independently of this interaction.
        if let Some(nbt) = super::mob_nbt(mob)
            && let Some(fastnbt::Value::Compound(equipment)) = nbt.get("equipment")
            && let Some(fastnbt::Value::Compound(feet)) = equipment.get("feet")
        {
            s.shoe_stack = fastnbt::to_bytes(feet).ok();
        }
    }
}
fn baby(mob: Entity<'_>) -> bool {
    mobs::require()
        .ok()
        .and_then(|m| m.age(mob))
        .is_some_and(|a| a < 0)
}
fn mushroom(player: Entity<'_>) -> bool {
    [Some(40), player.player_selected_slot()]
        .into_iter()
        .flatten()
        .any(|slot| {
            player
                .player_inventory_item(slot)
                .is_some_and(|id| super::pack2_items::tagged(FOOD, &id))
        })
}
fn player_hostile(passive: u32, holding: bool, retaliating: bool) -> bool {
    retaliating || (passive == 0 && !holding)
}
fn visible(world: World<'_>, mob: Entity<'_>, target: Entity<'_>) -> bool {
    let (Some(a), Some(b)) = (mob.view(), target.view()) else {
        return false;
    };
    let mut from = a.position;
    let mut to = b.position;
    from[1] += mob.eye_height().unwrap_or(1.615);
    to[1] += target.eye_height().unwrap_or(1.);
    world
        .raycast(from, to, Some(mob.id()))
        .is_some_and(|(block, _)| block.is_none())
}
fn target_candidate(mob: Entity<'_>, target: Entity<'_>) -> Option<Target> {
    let mobs = mobs::require().ok()?;
    let goals = mob_ai::require_goal_control().ok()?;
    let id = target.id();
    if id == mob.id()
        || target.flags() & entities::ENTITY_ALIVE == 0
        || mobs.allied(mob, target)
        || mobs.kind(target) == Some(KIND)
        || matches!(mobs.game_mode(target), Some(1 | 3))
        || goals.target_predicates(mob, id) & abi::native_target_predicate::CAN_ATTACK == 0
    {
        return None;
    }
    Some((id, mobs.uuid(target)?))
}

thread_local! {
    // An alert exists only during the receiving selector's synchronous start.
    static HERD_ALERT: Cell<Option<(i32, i32)>> = const { Cell::new(None) };
}

fn alert_herd(world: World<'_>, mob: Entity<'_>, attacker: i32) {
    let (Ok(entities), Ok(mobs), Ok(ai), Some(body)) = (
        entities::require(),
        mobs::require(),
        mob_ai::require(),
        mob.body(),
    ) else {
        return;
    };
    let range = mob.attribute_value("minecraft:follow_range").unwrap_or(16.);
    for id in entities.entities_matching(
        world,
        [body.min[0] - range, body.min[1] - 10., body.min[2] - range],
        [body.max[0] + range, body.max[1] + 10., body.max[2] + range],
        mob.id(),
        moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
    ) {
        entities.with_entity(world, id, |ally| {
            if mobs.kind(ally) == Some(KIND) && !baby(ally) && ai.target(ally).is_none() {
                HERD_ALERT.with(|alert| {
                    let previous = alert.replace(Some((id, attacker)));
                    ai.start_target_goal(ally, RETALIATION);
                    alert.set(previous);
                });
            }
        });
    }
}

fn closest_player(world: World<'_>, mob: Entity<'_>, range: f64) -> Option<Target> {
    let entities = entities::require().ok()?;
    let v = mob.view()?;
    let mut best = range * range;
    let mut selected = None;
    for id in entities.entities_matching(
        world,
        v.position.map(|x| x - range),
        v.position.map(|x| x + range),
        mob.id(),
        moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
    ) {
        if let Some(Some((distance, candidate))) = entities.with_entity(world, id, |target| {
            if target.registry_id() != "minecraft:player"
                || mushroom(target)
                || !visible(world, mob, target)
            {
                return None;
            }
            Some((
                distance2(v.position, target.view()?.position),
                target_candidate(mob, target)?,
            ))
        }) && distance <= best
        {
            best = distance;
            selected = Some(candidate);
        }
    }
    selected
}

fn target_goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>, s: &mut State) -> bool {
    let (Ok(ai), Ok(mobs), Ok(entities)) =
        (mob_ai::require(), mobs::require(), entities::require())
    else {
        return false;
    };
    if phase == goal_phase::STOP {
        ai.set_target(world, mob, None);
        s.target = None;
        s.retaliation = false;
        s.unseen = 0;
        s.save(mob);
        return false;
    }
    if !mobs.passengers(mob).is_empty() {
        return false;
    }
    let range = mob.attribute_value("minecraft:follow_range").unwrap_or(16.);
    match phase {
        goal_phase::CAN_START => {
            let candidate = |id| {
                entities
                    .with_entity(world, id, |target| target_candidate(mob, target))
                    .flatten()
            };
            let (target, hit) = if key == RETALIATION {
                if let Some((target, hit)) = ai
                    .last_hurt_by(mob)
                    .filter(|(_, hit)| s.last_hit != Some(*hit))
                    .filter(|(_, hit)| mob.age().is_some_and(|age| age.saturating_sub(*hit) <= 100))
                    .and_then(|(id, hit)| Some((candidate(id)?, hit)))
                {
                    (Some(target), Some(hit))
                } else {
                    let alert = HERD_ALERT.get().filter(|(ally, _)| *ally == mob.id());
                    (alert.and_then(|(_, id)| candidate(id)), None)
                }
            } else if s.passive == 0 && random(50) == 0 {
                // Java halves the interval because the selector ticks on alternate ticks.
                (closest_player(world, mob, range), None)
            } else {
                (None, None)
            };
            let Some(target) = target else {
                return false;
            };
            s.pending_target = Some(target);
            s.pending_hit = hit;
            s.save(mob)
        }
        goal_phase::START => {
            let Some((id, uuid)) = s.pending_target.take() else {
                return false;
            };
            let hit = s.pending_hit.take();
            if let Some(hit) = hit {
                s.last_hit = Some(hit);
            }
            let juvenile_retaliation = key == RETALIATION && baby(mob);
            let admitted = !juvenile_retaliation && ai.set_target(world, mob, Some(id));
            s.target = admitted.then_some((id, uuid));
            s.retaliation = admitted && key == RETALIATION;
            s.unseen = 0;
            s.save(mob);
            // Juveniles alert the herd without keeping an attack target themselves.
            if hit.is_some() && (admitted || juvenile_retaliation) {
                alert_herd(world, mob, id);
            }
            false
        }
        goal_phase::CONTINUE => {
            let (Some((id, uuid)), Some(v)) = (s.target, mob.view()) else {
                return false;
            };
            if ai.target(mob) != Some(id) {
                return false;
            }
            entities
                .with_entity(world, id, |target| {
                    if target_candidate(mob, target) != Some((id, uuid))
                        || !target
                            .view()
                            .is_some_and(|t| distance2(v.position, t.position) <= range * range)
                        || (target.registry_id() == "minecraft:player"
                            && !player_hostile(s.passive, mushroom(target), s.retaliation))
                    {
                        return false;
                    }
                    let before = s.unseen;
                    s.unseen = if visible(world, mob, target) {
                        0
                    } else {
                        before.saturating_add(1)
                    };
                    if before != s.unseen {
                        s.save(mob);
                    }
                    s.unseen <= if s.retaliation { 150 } else { 30 }
                })
                .unwrap_or(false)
        }
        _ => false,
    }
}

pub fn owns(key: u64) -> bool {
    matches!(key, TARGET | RETALIATION | MELEE)
}
pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    if key != MELEE {
        return phase != goal_phase::TICK
            && target_goal(phase, key, world, mob, &mut State::load(mob));
    }
    let mut s = State::load(mob);
    let (Ok(ai), Ok(es), Ok(m), Some(v)) = (
        mob_ai::require(),
        entities::require(),
        mobs::require(),
        mob.view(),
    ) else {
        return false;
    };
    if phase == goal_phase::STOP {
        ai.stop(mob);
        s.fight_start = None;
        s.save(mob);
        return false;
    }
    let Some(id) = ai.target(mob) else {
        return false;
    };
    if !m.passengers(mob).is_empty() {
        return false;
    }
    match phase {
        goal_phase::START => {
            s.fight_start = Some(v.position);
            s.save(mob);
        }
        goal_phase::TICK => {
            es.with_entity(world, id, |e| {
                let Some(t) = e.view() else { return };
                let width = e.body().map_or(0.6, |b| b.max[0] - b.min[0]);
                if distance2(v.position, t.position) < (3. + WIDTH + width).powi(2) {
                    if s.animation == Animation::None {
                        s.start(Animation::attack(random(3)));
                    }
                    ai.look_at(mob, t.position);
                } else if let Some(start) = s.fight_start {
                    if distance2(v.position, start) < 225. {
                        ai.walk_to(mob, t.position, 1.25);
                    } else {
                        ai.walk_to(mob, start, 1.65);
                    }
                }
            });
            s.save(mob);
        }
        _ => {}
    }
    es.with_entity(world, id, |e| e.flags() & entities::ENTITY_ALIVE != 0)
        .unwrap_or(false)
}
fn strike(world: World<'_>, mob: Entity<'_>, target: Entity<'_>, strength: f64, angle: f64) {
    let (Some(v), Some(t)) = (mob.view(), target.view()) else {
        return;
    };
    let width = target.body().map_or(0.6, |b| b.max[0] - b.min[0]);
    if distance2(v.position, t.position) >= (WIDTH + width + 1.8).powi(2)
        || !visible(world, mob, target)
    {
        return;
    }
    target.hurt_by(
        mob.id(),
        "minecraft:mob_attack",
        mob.attribute_value("minecraft:attack_damage").unwrap_or(9.) as f32,
    );
    let p = strength
        * (1.
            - target
                .attribute_value("minecraft:knockback_resistance")
                .unwrap_or(0.)
                .clamp(0., 1.));
    let yaw = (f64::from(v.yaw) + angle).to_radians();
    if p > 0. {
        target.change(&EntityChange {
            mask: entities::SET_MOTION,
            motion: [
                t.motion[0] * 0.5 - yaw.sin() * p,
                if t.on_ground {
                    (t.motion[1] * 0.5 + p).min(0.4)
                } else {
                    t.motion[1]
                },
                t.motion[2] * 0.5 + yaw.cos() * p,
            ],
            ..Default::default()
        });
    }
}
pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    let below = Pos {
        y: check.position.y - 1,
        ..check.position
    };
    world
        .raw_brightness(check.position, 0)
        .is_some_and(|l| l > 8)
        && (world.block_solid(below) == Some(true)
            || block_name(world, below).is_some_and(|id| {
                tags::require().is_ok_and(|t| t.contains("block", "alexsmobs:tusklin_spawns", &id))
            }))
}
fn block_name(world: World<'_>, p: Pos) -> Option<String> {
    let mut state = [0];
    if !world.read(&[p], &mut state) {
        return None;
    }
    let name = content::require().ok()?.describe_state(state[0])?;
    Some(name.split('[').next()?.to_owned())
}
fn drop_equipment(world: World<'_>, mob: Entity<'_>, s: &mut State) {
    let (Some(v), Ok(stacks)) = (mob.view(), stacks::require()) else {
        return;
    };
    if s.saddled {
        let stack = super::MobNbt::from([
            (
                "id".into(),
                fastnbt::Value::String("minecraft:saddle".into()),
            ),
            ("count".into(), fastnbt::Value::Int(1)),
        ]);
        if let Ok(bytes) = fastnbt::to_bytes(&stack) {
            stacks.spawn(world, v.position, [0.; 3], &bytes);
        }
    }
    sync_shoes(mob, s);
    if let Some(bytes) = s.shoe_drop()
        && equipment::require().is_ok_and(|eq| eq.set_living_equipment(mob, Slot::Feet, None, true))
    {
        stacks.spawn(world, v.position, [0.; 3], &bytes);
    }
    s.saddled = false;
    s.shoes = false;
    s.shoe_stack = None;
}
fn death(world: World<'_>, mob: Entity<'_>) {
    if let Ok(loot) = mobs::require_loot() {
        loot.select_default(mob, "alexsmobs:entities/tusklin");
    }
    let mut s = State::load(mob);
    drop_equipment(world, mob, &mut s);
    s.save(mob);
}
pub fn interact(click: &mut UseMob<'_>) -> UseResult {
    let (Some(mob), Some(player), Ok(m)) = (click.mob, click.player, mobs::require()) else {
        return UseResult::Pass;
    };
    let raw = click.stack.read();
    let item = raw
        .as_deref()
        .and_then(super::pack2_items::item)
        .unwrap_or_default();
    let mut s = State::load(mob);
    sync_shoes(mob, &mut s);
    let adult = !baby(mob);
    if item == "minecraft:saddle" && !s.saddled && adult {
        s.saddled = true;
    } else if item == SHOES && !s.shoes && adult {
        let Ok(eq) = equipment::require() else {
            return UseResult::Fail;
        };
        if !eq
            .living_armor(mob)
            .is_some_and(|armor| armor[3] == "minecraft:air")
            || !raw.as_deref().is_some_and(|raw| s.equip_shoes(raw))
            || !eq.set_living_equipment(mob, Slot::Feet, s.shoe_stack.as_deref(), true)
        {
            return UseResult::Fail;
        }
        s.native_shoes = true;
        if !s.save(mob) {
            eq.set_living_equipment(mob, Slot::Feet, None, true);
            return UseResult::Fail;
        }
        if !click.creative {
            click.stack.shrink(1);
        }
        return UseResult::Success;
    } else if super::pack2_items::tagged(FOOD, &item)
        && (s.passive == 0 || m.health(mob).is_some_and(|(hp, max)| hp < max))
    {
        s.passive = s.passive.saturating_add(1200);
        if !s.save(mob) {
            return UseResult::Fail;
        }
        m.heal(mob, 6.);
        if !click.creative {
            click.stack.shrink(1);
        }
        return UseResult::Success;
    } else if super::pack2_items::tagged(BREED, &item) {
        return if m.feed_breeding(mob, player, &mut click.stack) {
            UseResult::Success
        } else {
            UseResult::Pass
        };
    } else if adult
        && s.saddled
        && !click.sneaking
        && s.animation != Animation::Buck
        && m.passengers(mob).is_empty()
        && item != "minecraft:name_tag"
    {
        let height = mob.body().map_or(1.9, |b| b.max[1] - b.min[1]);
        m.set_seat_offset(
            mob,
            0,
            rider_offset(height, s.animation, s.tick, s.walk_position, s.walk_speed),
        );
        return if player.start_riding(mob.id(), false) {
            UseResult::Success
        } else {
            UseResult::Fail
        };
    } else {
        return UseResult::Pass;
    }
    if !s.save(mob) {
        return UseResult::Fail;
    }
    if !click.creative {
        click.stack.shrink(1);
    }
    UseResult::Success
}
fn controlling_player(
    saddled: bool,
    passengers: &[i32],
    mut is_player: impl FnMut(i32) -> bool,
) -> Option<i32> {
    if !saddled {
        return None;
    }
    passengers.iter().copied().find(|&id| is_player(id))
}

pub fn travel(world: World<'_>, mob: Entity<'_>) -> Option<[f64; 3]> {
    let (m, es, ai) = (
        mobs::require().ok()?,
        entities::require().ok()?,
        mob_ai::require().ok()?,
    );
    let rider = controlling_player(State::load(mob).saddled, &m.passengers(mob), |id| {
        es.with_entity(world, id, |e| e.registry_id() == "minecraft:player")
            .unwrap_or(false)
    })?;
    es.with_entity(world, rider, |player| {
        if player.registry_id() != "minecraft:player" {
            return None;
        }
        let view = player.view()?;
        mob.change(&EntityChange {
            mask: entities::SET_YAW | entities::SET_BODY_YAW | entities::SET_HEAD_YAW,
            yaw: view.yaw,
            body_yaw: view.yaw,
            head_yaw: view.yaw,
            ..Default::default()
        });
        mob.set_pitch(view.pitch * 0.25);
        ai.stop(mob);
        ai.set_target(world, mob, None);
        Some([0., 0., 1.])
    })
    .flatten()
}
fn ridden_tick(world: World<'_>, mob: Entity<'_>, s: &mut State) {
    let (Ok(m), Ok(es), Some(v)) = (mobs::require(), entities::require(), mob.view()) else {
        return;
    };
    let passengers = m.passengers(mob);
    let movement = s
        .last_position
        .map_or(0., |p| (v.position[0] - p[0]).hypot(v.position[2] - p[2]));
    s.last_position = Some(v.position);
    s.walk_speed += ((movement * 4.).min(1.) - s.walk_speed) * 0.4;
    s.walk_position = (s.walk_position + s.walk_speed) % (std::f64::consts::TAU / 0.7);
    if passengers.is_empty() {
        s.riding = 0;
        mob.set_step_height(1.1);
        return;
    }
    s.riding = s.riding.saturating_add(1);
    if s.riding >= s.max_ride() && s.animation != Animation::Buck {
        s.start(Animation::Buck);
    }
    let height = mob.body().map_or(1.9, |b| b.max[1] - b.min[1]);
    let offset = rider_offset(height, s.animation, s.tick, s.walk_position, s.walk_speed);
    for index in 0..passengers.len() {
        m.set_seat_offset(mob, index, offset);
    }
    if s.animation == Animation::Buck
        && s.tick >= 6
        && let Some(rider) = controlling_player(s.saddled, &passengers, |id| {
            es.with_entity(world, id, |e| e.registry_id() == "minecraft:player")
                .unwrap_or(false)
        })
    {
        for id in passengers {
            es.with_entity(world, id, |e| {
                e.stop_riding();
                if id != rider {
                    return;
                }
                let resistance = e
                    .attribute_value("minecraft:knockback_resistance")
                    .unwrap_or(0.)
                    .clamp(0., 1.);
                let strength = s.launch_strength() * (1. - resistance);
                let yaw = f64::from(v.yaw).to_radians();
                e.set_position([
                    v.position[0],
                    v.position[1] + mob.eye_height().unwrap_or(1.615) + 1.,
                    v.position[2],
                ]);
                if strength > 0. {
                    e.change(&EntityChange {
                        mask: entities::SET_MOTION,
                        motion: [
                            v.motion[0] - yaw.sin() * strength,
                            strength,
                            v.motion[2] + yaw.cos() * strength,
                        ],
                        ..Default::default()
                    });
                }
            });
        }
        s.riding = 0;
        return;
    }
    let moving = v.motion[0].powi(2) + v.motion[2].powi(2) > 0.1;
    mob.set_step_height(if moving { 2. } else { 1.1 });
    if moving && let Some(body) = mob.body() {
        for id in es.entities_matching(
            world,
            body.min.map(|x| x - 1.),
            body.max.map(|x| x + 1.),
            mob.id(),
            moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
        ) {
            if passengers.contains(&id) {
                continue;
            }
            es.with_entity(world, id, |e| {
                let Some(t) = e.view() else { return };
                if t.kind & abi::ENTITY_LIVING == 0
                    || m.kind(e) == Some(KIND)
                    || e.vehicle() == Some(mob.id())
                {
                    return;
                }
                e.hurt_by(
                    mob.id(),
                    "minecraft:mob_attack",
                    4. + random(1 << 24) as f32 / (1 << 24) as f32 * 3.,
                );
                if t.on_ground {
                    let dx = t.position[0] - v.position[0];
                    let dz = t.position[2] - v.position[2];
                    let d = (dx * dx + dz * dz).max(0.001);
                    e.change(&EntityChange {
                        mask: entities::SET_MOTION,
                        motion: [
                            t.motion[0] + dx / d * 0.5,
                            t.motion[1] + 0.5,
                            t.motion[2] + dz / d * 0.5,
                        ],
                        ..Default::default()
                    });
                }
            });
        }
    }
}
fn rut_tick(world: World<'_>, mob: Entity<'_>, s: &mut State) {
    let (Ok(m), Ok(c), Some(v)) = (mobs::require(), content::require(), mob.view()) else {
        return;
    };
    let p = Pos {
        x: v.position[0].floor() as i32,
        y: v.position[1].floor() as i32,
        z: v.position[2].floor() as i32,
    };
    let below = Pos { y: p.y - 1, ..p };
    if s.animation == Animation::Rut
        && s.tick == 23
        && random(3) == 0
        && block_name(world, below).as_deref() == Some("minecraft:grass_block")
    {
        if baby(mob)
            && random(3) == 0
            && world
                .block_movement_properties(p)
                .is_some_and(|b| b.replaceable)
            && let Some(state) = c.state("minecraft:brown_mushroom")
        {
            world.write(&[abi::BlockUpdate {
                position: p,
                state,
                flags: abi::UPDATE_ALL,
            }]);
            if let Ok(fx) = effects::require() {
                fx.emit_game_event(world, "minecraft:block_destroy", v.position, Some(mob.id()));
                fx.play_sound(world, v.position, "minecraft:item.crop.plant", 0, 1., 1.);
            }
        }
        if let Some(state) = c.state("minecraft:dirt") {
            world.write(&[abi::BlockUpdate {
                position: below,
                state,
                flags: abi::UPDATE_CLIENTS,
            }]);
            m.heal(mob, 5.);
        }
    }
    if s.animation == Animation::None
        && random(if baby(mob) { 140 } else { 70 }) == 0
        && block_name(world, below).as_deref() == Some("minecraft:grass_block")
        && random(3) == 0
    {
        let recent = mob_ai::require()
            .ok()
            .and_then(|ai| ai.last_hurt_by(mob))
            .is_some_and(|(id, _)| {
                entities::require().is_ok_and(|es| {
                    es.with_entity(world, id, |e| {
                        e.view()
                            .is_some_and(|t| distance2(v.position, t.position) <= 900.)
                    })
                    .unwrap_or(false)
                })
            });
        if !recent {
            s.start(Animation::Rut);
        }
    }
}
fn convert(world: World<'_>, mob: Entity<'_>, s: &mut State) -> bool {
    if world.dimension_id() != Some("minecraft:the_nether") {
        return false;
    }
    if super::mob_nbt(mob)
        .is_some_and(|nbt| matches!(nbt.get("NoAI"), Some(fastnbt::Value::Byte(1))))
    {
        return false;
    }
    s.conversion = s.conversion.saturating_add(1);
    if s.conversion <= 300 {
        return false;
    }
    let (Ok(m), Ok(es), Some(v)) = (mobs::require(), entities::require(), mob.view()) else {
        return false;
    };
    let Some(id) = m.spawn(world, "minecraft:hoglin", v.position) else {
        return false;
    };
    es.with_entity(world, id, |hoglin| {
        if let Some(age) = m.age(mob) {
            m.set_age(hoglin, age);
        }
        hoglin.add_effect("minecraft:nausea", 200, 0, false, true);
    });
    if mob.discard() {
        drop_equipment(world, mob, s);
        true
    } else {
        es.with_entity(world, id, |e| e.discard());
        false
    }
}
fn spawned(_: World<'_>, mob: Entity<'_>, _: u8, _: u64, claimed: bool) -> bool {
    if !claimed {
        return true;
    }
    if random(100) < 34
        && let Ok(m) = mobs::require()
    {
        m.set_age(mob, -24000);
    }
    true
}
pub fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(ai), Ok(es)) = (mob_ai::require(), entities::require()) else {
        return;
    };
    if mob.age() == Some(1)
        && let Ok(g) = mob_ai::require_goal_control()
    {
        for (kind, priority, speed, target) in [
            (native::SWIM, 1, 1., ""),
            (native::FOLLOW_PARENT, 6, 1.1, ""),
            (native::WANDER, 7, 0.6, ""),
            (native::LOOK_AT_ENTITY, 8, 15., "minecraft:player"),
            (native::LOOK_AROUND, 8, 1., ""),
        ] {
            g.add(mob, kind, priority, speed, target);
        }
        if baby(mob) {
            g.add(mob, native::ESCAPE_DANGER, 4, 1.25, "");
        }
    }
    if !baby(mob)
        && mob.age().is_some_and(|a| a % 20 == 0)
        && let Ok(g) = mob_ai::require_goal_control()
    {
        g.remove(mob, native::ESCAPE_DANGER, Some(4));
    }
    let mut s = State::load(mob);
    sync_shoes(mob, &mut s);
    if convert(world, mob, &mut s) {
        return;
    }
    s.advance();
    if let (Some(id), Some((strength, angle))) = (ai.target(mob), s.animation.strike(s.tick)) {
        es.with_entity(world, id, |e| strike(world, mob, e, strength, angle));
    }
    ridden_tick(world, mob, &mut s);
    rut_tick(world, mob, &mut s);
    // The release persists PassiveTicks but never decrements it.
    s.save(mob);
}
pub fn require() -> Result<(), InterfaceUnavailable> {
    mob_ai::require()?.require_extension(MobAiExtension::ImmediateTargetGoal)?;
    let c = content::require()?;
    for ext in [
        WorldExtension::RawBrightness,
        WorldExtension::DescribeState,
        WorldExtension::BlockSolid,
        WorldExtension::Dimension,
        WorldExtension::MovementProperties,
        WorldExtension::Raycast,
    ] {
        c.require_extension(ext)?;
    }
    let e = entities::require()?;
    for ext in [
        EntitiesExtension::PlayerInventory,
        EntitiesExtension::PlayerFlight,
        EntitiesExtension::CombatEffects,
        EntitiesExtension::Carriers,
    ] {
        e.require_extension(ext)?;
    }
    let m = mobs::require()?;
    for ext in [
        MobsExtension::LogicalBreeding,
        MobsExtension::PetsSeats,
        MobsExtension::SuccessfulSpawns,
    ] {
        m.require_extension(ext)?;
    }
    items::require_defaults()?;
    let eq = equipment::require()?;
    eq.require_living_armor()?;
    eq.require_living_actions()?;
    moddedmc_api::enchantments::require()?.require_admission()?;
    mobs::require_loot()?.require_select_default()?;
    let fx = effects::require()?;
    fx.require_mob_sounds()?;
    fx.require_game_events()?;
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
            carrier: "minecraft:pig",
            attributes: &[
                ("minecraft:max_health", 40.),
                ("minecraft:attack_damage", 9.),
                ("minecraft:movement_speed", 0.3_f32 as f64),
                ("minecraft:knockback_resistance", 0.9_f32 as f64),
                ("minecraft:follow_range", 16.),
            ],
        },
    )?;
    entities::require().map_err(missing)?.mob_geometry(
        reg,
        KIND,
        [WIDTH as f32, 1.9, 1.615],
        false,
        "",
    )?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: BIOMES,
            category: SpawnCategory::Creature,
            weight: 18,
            min_count: 3,
            max_count: 5,
            location: SpawnLocation::OnGround,
            carrier_rules: false,
        },
        super::spawn_rule,
    )?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, KIND)?;
    for (key, priority, controls) in [
        (RETALIATION, 1, goal_control::TARGET),
        (TARGET, 2, goal_control::TARGET),
        (MELEE, 2, goal_control::MOVE),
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
    m.add_breeding_goal(reg, KIND, 5, 1.)?;
    m.on_spawned(reg, KIND, spawned)?;
    m.on_death(reg, KIND, death)?;
    interaction::require()
        .map_err(missing)?
        .on_use_mob(reg, KIND, super::pack2::use_mob)?;
    let defaults =
        fastnbt::to_bytes(&shoe_defaults()).map_err(|_| RegistrationError::InvalidDefinition)?;
    items::require_defaults().map_err(missing)?.add_item(
        reg,
        &Item {
            id: SHOES,
            display_name: "Ancient Hogshoes",
            carrier: "minecraft:paper",
            model: "minecraft:item/leather_boots",
        },
        &defaults,
    )?;
    let enchantments = moddedmc_api::enchantments::require().map_err(missing)?;
    for &enchantment in SHOE_ENCHANTMENTS {
        enchantments.add_enchantment_support(reg, enchantment, SHOES, true)?;
    }
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "alexsmobs:tusklin_idle",
        "alexsmobs:tusklin_hurt",
        "alexsmobs:tusklin_hurt",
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

fn shoe_defaults() -> super::MobNbt {
    use fastnbt::Value;
    super::MobNbt::from([
        ("id".into(), Value::String("minecraft:paper".into())),
        (
            "components".into(),
            Value::Compound(super::MobNbt::from([
                ("minecraft:max_stack_size".into(), Value::Int(1)),
                (
                    "minecraft:enchantable".into(),
                    Value::Compound(super::MobNbt::from([("value".into(), Value::Int(1))])),
                ),
            ])),
        ),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn saddle_and_shoes_survive_state_roundtrip_and_change_bucking() {
        let s = State {
            passive: 1200,
            saddled: true,
            shoes: true,
            ..Default::default()
        };
        let restored: State = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
        assert!(restored.saddled && restored.shoes);
        assert_eq!(restored.passive, 1200);
        assert_eq!(
            (restored.max_ride(), restored.launch_strength()),
            (160, 0.4)
        );
        let bare = State::default();
        assert_eq!((bare.max_ride(), bare.launch_strength()), (60, 0.9));
    }

    #[test]
    fn hogshoes_keep_components_through_save_and_drop() {
        use fastnbt::Value;
        let original = super::super::MobNbt::from([
            ("id".into(), Value::String(SHOES.into())),
            ("count".into(), Value::Int(1)),
            (
                "components".into(),
                Value::Compound(super::super::MobNbt::from([(
                    "minecraft:enchantments".into(),
                    Value::Compound(super::super::MobNbt::from([(
                        "minecraft:feather_falling".into(),
                        Value::Int(3),
                    )])),
                )])),
            ),
        ]);
        let mut state = State::default();
        let bytes = fastnbt::to_bytes(&original).unwrap();
        assert!(state.equip_shoes(&bytes));
        assert!(!state.equip_shoes(&bytes));
        let saved: State = serde_json::from_slice(&serde_json::to_vec(&state).unwrap()).unwrap();
        assert_eq!(
            fastnbt::from_bytes::<super::super::MobNbt>(&saved.shoe_drop().unwrap()).unwrap(),
            original
        );
        let legacy: State = serde_json::from_str(r#"{"shoes":true}"#).unwrap();
        assert_eq!(
            super::super::pack2_items::item(&legacy.shoe_drop().unwrap()).as_deref(),
            Some(SHOES)
        );
        assert!(State::default().shoe_drop().is_none());
    }

    #[test]
    fn hogshoes_have_only_release_foot_enchantment_admission() {
        use fastnbt::Value;
        let defaults = shoe_defaults();
        let Value::Compound(components) = &defaults["components"] else {
            panic!("components")
        };
        assert_eq!(components["minecraft:max_stack_size"], Value::Int(1));
        assert_eq!(
            components["minecraft:enchantable"],
            Value::Compound(super::super::MobNbt::from([(
                "value".into(),
                Value::Int(1)
            )]))
        );
        assert_eq!(
            SHOE_ENCHANTMENTS,
            [
                "minecraft:feather_falling",
                "minecraft:depth_strider",
                "minecraft:frost_walker",
                "minecraft:soul_speed"
            ]
        );
    }
    #[test]
    fn source_attack_windows() {
        for (roll, duration, hit) in [
            (0, 15, (0.9, 0.)),
            (1, 25, (0.5, -90.)),
            (2, 25, (0.5, 90.)),
        ] {
            let mut s = State::default();
            s.start(Animation::attack(roll));
            for tick in 1..duration {
                s.advance();
                assert_eq!(s.animation.strike(s.tick), (tick == 6).then_some(hit));
            }
            s.advance();
            assert_eq!(s.animation, Animation::None);
        }
    }
    #[test]
    fn mushrooms_prevent_proactive_attacks_but_not_revenge() {
        assert!(player_hostile(0, false, false));
        assert!(!player_hostile(1200, false, false));
        assert!(!player_hostile(0, true, false));
        assert!(player_hostile(1200, true, true));
    }

    #[test]
    fn buck_selects_only_the_first_player_on_a_saddled_tusklin() {
        let passengers = [10, 20, 30];
        let is_player = |id| id == 20 || id == 30;
        assert_eq!(controlling_player(true, &passengers, is_player), Some(20));
        assert_eq!(controlling_player(true, &[10], is_player), None);
        assert_eq!(controlling_player(false, &passengers, is_player), None);
    }

    #[test]
    fn rider_offsets_follow_source_keyframes() {
        for (animation, tick, y, z) in [
            (Animation::None, 0, 1.6, 0.4),
            (Animation::GoreLeft, 4, 1.6, 0.),
            (Animation::GoreRight, 5, 1.6, 0.7),
            (Animation::Fling, 3, 1.3, 0.4),
            (Animation::Fling, 6, 1.6, 0.4),
            (Animation::Buck, 4, 2.24, 0.),
            (Animation::Buck, 5, 2.24, 0.),
            (Animation::Buck, 10, 1.6, 0.4),
        ] {
            let offset = rider_offset(1.9, animation, tick, 0., 0.);
            assert!((offset[1] - y).abs() < 1e-9);
            assert!((offset[2] - z).abs() < 1e-9);
        }
        let offset = rider_offset(
            1.9,
            Animation::None,
            0,
            std::f64::consts::FRAC_PI_2 / 0.7,
            1.,
        );
        assert!((offset[1] - 1.7).abs() < 1e-9);
    }

    #[test]
    fn retaliation_bypasses_the_mushroom_and_passive_checks() {
        assert!(!player_hostile(1200, false, false));
        assert!(!player_hostile(0, true, false));
        assert!(player_hostile(0, false, false));
        assert!(player_hostile(1200, true, true));
    }
}
