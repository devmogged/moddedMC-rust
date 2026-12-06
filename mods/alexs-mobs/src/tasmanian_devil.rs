//! Tasmanian devil behaviour from Alex's Mobs 1.22.9.
use super::{pack2_items as items, random};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, World},
    effects,
    entities::{self, Entity, EntityChange},
    interaction::{self, UseMob, UseResult},
    mob_ai::{self, Goal, goal_control, goal_phase, native_goal_kind as native},
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    stacks, tags,
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:tasmanian_devil";
pub const MELEE: u64 = 63091;
pub const TEMPT: u64 = 63092;
pub const ITEMS: u64 = 63093;
const HOWL_FOOD: &str = "alexsmobs:tasmanian_devil_howling_foods";
const BIOMES: &str = "#minecraft:is_forest|terralith:birch_taiga|terralith:blooming_valley|terralith:mirage_isles|terralith:lavender_valley|terralith:lavender_forest|terralith:moonlight_grove|terralith:moonlight_valley|terralith:sakura_grove|terralith:sakura_valley|terralith:temperate_highlands";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
enum Rest {
    #[default]
    Awake,
    Sitting,
    Basking,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Animation {
    Attack,
    Howl,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    rest: Rest,
    sitting: u16,
    max_sit: u16,
    animation: Option<(Animation, u8)>,
    scare: u8,
    attack_delay: u8,
    tempt_delay: u8,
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
            .unwrap_or_default()
    }

    fn save(&self, mob: Entity<'_>) {
        if let (Ok(m), Ok(b)) = (mobs::require(), serde_json::to_vec(self)) {
            m.set_state(mob, &b);
        }
    }

    fn howl(&mut self) -> bool {
        if matches!(self.animation, Some((Animation::Howl, _))) {
            return false;
        }
        self.animation = Some((Animation::Howl, 0));
        self.rest = Rest::Sitting;
        self.max_sit = self.max_sit.max(25);
        true
    }

    fn advance(&mut self) -> Option<(Animation, u8)> {
        let current = self.animation;
        if let Some((anim, tick)) = current {
            let duration = if anim == Animation::Howl { 40 } else { 8 };
            self.animation = (tick + 1 < duration).then_some((anim, tick + 1));
            if anim == Animation::Howl && tick > 3 {
                self.scare = 40;
            }
        }
        current
    }

    fn rest_tick(&mut self, interrupted: bool, still: bool) {
        if self.rest != Rest::Awake {
            self.sitting += 1;
            if self.sitting > self.max_sit {
                self.rest = Rest::Awake;
                self.sitting = 0;
                self.max_sit = 75 + random(50) as u16;
            }
        }
        if still && self.animation.is_none() && self.rest == Rest::Awake && random(100) == 0 {
            self.sitting = 0;
            self.max_sit = 100 + random(550) as u16;
            self.rest = if random(2) == 0 {
                Rest::Sitting
            } else {
                Rest::Basking
            };
        }
        if interrupted {
            self.rest = Rest::Awake;
        }
    }
}

fn meat(id: &str) -> bool {
    // The modern food component no longer exposes the source isMeat flag.
    super::snow_leopard::meat(id)
}

fn howl_food(id: &str) -> bool {
    items::tagged(HOWL_FOOD, id)
}

fn edible_drop(id: &str) -> bool {
    id == "minecraft:bone" || meat(id)
}

fn sound(world: World<'_>, mob: Entity<'_>, id: &str, volume: f32, event: &str) {
    if let (Ok(fx), Some(v)) = (effects::require(), mob.view()) {
        fx.play_sound(world, v.position, id, 5, volume, 1.);
        fx.emit_game_event(world, event, v.position, Some(mob.id()));
    }
}

fn drop_item(world: World<'_>, position: [f64; 3], id: &str) {
    let nbt = super::MobNbt::from([
        ("id".into(), fastnbt::Value::String(id.into())),
        ("count".into(), fastnbt::Value::Int(1)),
    ]);
    if let (Ok(st), Ok(bytes)) = (stacks::require(), fastnbt::to_bytes(&nbt)) {
        st.spawn(world, position, [0., 0.04, 0.], &bytes);
    }
}

fn prey(id: &str) -> bool {
    matches!(id, "minecraft:chicken" | "minecraft:rabbit")
}

// shortcut: native Monster class membership is not exposed by the ABI; use
// vanilla monster IDs until a generic entity classification query is available.
pub(super) fn monster(id: &str) -> bool {
    matches!(
        id,
        "minecraft:blaze"
            | "minecraft:bogged"
            | "minecraft:breeze"
            | "minecraft:cave_spider"
            | "minecraft:creeper"
            | "minecraft:elder_guardian"
            | "minecraft:enderman"
            | "minecraft:endermite"
            | "minecraft:evoker"
            | "minecraft:ghast"
            | "minecraft:guardian"
            | "minecraft:hoglin"
            | "minecraft:husk"
            | "minecraft:magma_cube"
            | "minecraft:phantom"
            | "minecraft:piglin"
            | "minecraft:piglin_brute"
            | "minecraft:pillager"
            | "minecraft:ravager"
            | "minecraft:shulker"
            | "minecraft:silverfish"
            | "minecraft:skeleton"
            | "minecraft:slime"
            | "minecraft:spider"
            | "minecraft:stray"
            | "minecraft:vex"
            | "minecraft:vindicator"
            | "minecraft:warden"
            | "minecraft:witch"
            | "minecraft:wither"
            | "minecraft:wither_skeleton"
            | "minecraft:zoglin"
            | "minecraft:zombie"
            | "minecraft:zombie_villager"
            | "minecraft:zombified_piglin"
            | "minecraft:drowned"
            | "minecraft:creaking"
    )
}

fn bone_victim(id: &str) -> bool {
    prey(id)
        || tags::require().is_ok_and(|t| {
            t.contains("entity_type", "minecraft:undead", id)
                || t.contains("entity_type", "minecraft:breedable", id)
                || t.contains("entity_type", "alexsmobs:passive_land_animals", id)
        })
}

fn target(world: World<'_>, mob: Entity<'_>) -> Option<(i32, [f64; 3])> {
    let id = mob_ai::require().ok()?.target(mob)?;
    entities::require()
        .ok()?
        .with_entity(world, id, |e| {
            let at = e.view()?.position;
            (e.flags() & entities::ENTITY_ALIVE != 0).then_some((id, at))
        })
        .flatten()
}

fn attack_lunge(motion: [f64; 3], yaw: f32) -> [f64; 3] {
    let (sin, cos) = f64::from(yaw).to_radians().sin_cos();
    [motion[0] - sin * 0.02, motion[1], motion[2] + cos * 0.02]
}

fn hit(world: World<'_>, mob: Entity<'_>) {
    let (Ok(ai), Ok(es), Some(v), Some((id, _))) = (
        mob_ai::require(),
        entities::require(),
        mob.view(),
        target(world, mob),
    ) else {
        return;
    };
    es.with_entity(world, id, |e| {
        let Some(t) = e.view() else { return };
        let mut eye = v.position;
        eye[1] += mob.eye_height().unwrap_or(0.68);
        let mut at = t.position;
        at[1] += e.eye_height().unwrap_or(0.5);
        if !world
            .raycast(eye, at, Some(mob.id()))
            .is_some_and(|(block, _)| block.is_none())
        {
            return;
        }
        mob.change(&EntityChange {
            mask: moddedmc_api::abi::SET_MOTION,
            motion: attack_lunge(v.motion, v.yaw),
            ..Default::default()
        });
        let dx = t.position[0] - v.position[0];
        let dz = t.position[2] - v.position[2];
        let norm = dx.hypot(dz);
        if norm > 0.001 {
            let strength = 1.
                - e.attribute_value("minecraft:knockback_resistance")
                    .unwrap_or(0.)
                    .clamp(0., 1.);
            if strength > 0. {
                e.change(&EntityChange {
                    mask: moddedmc_api::abi::SET_MOTION,
                    motion: [
                        t.motion[0] * 0.5 - dx / norm * strength,
                        if t.on_ground {
                            (t.motion[1] * 0.5 + strength).min(0.4)
                        } else {
                            t.motion[1]
                        },
                        t.motion[2] * 0.5 - dz / norm * strength,
                    ],
                    ..Default::default()
                });
            }
        }
        let damage = mobs::require_lifecycle()
            .ok()
            .and_then(|m| m.attribute_base(mob, "minecraft:attack_damage"))
            .unwrap_or(2.);
        if ai.attack(world, mob, id, damage as f32)
            && (e.flags() & entities::ENTITY_ALIVE == 0
                || mobs::require()
                    .ok()
                    .and_then(|m| m.health(e))
                    .is_some_and(|(hp, _)| hp <= 0.))
            && bone_victim(e.registry_id())
            && random(2) == 0
        {
            drop_item(world, t.position, "minecraft:bone");
        }
    });
}

fn scare(world: World<'_>, mob: Entity<'_>, ticks: u8) {
    let (Ok(es), Ok(ai), Some(v)) = (entities::require(), mob_ai::require(), mob.view()) else {
        return;
    };
    let [x, y, z] = v.position;
    for id in es.entities_in(
        world,
        [x - 16., y - 8., z - 16.],
        [x + 16., y + 8., z + 16.],
        mob.id(),
    ) {
        es.with_entity(world, id, |e| {
            if !monster(e.registry_id()) {
                return;
            }
            ai.set_target(world, e, None);
            // shortcut: clearing the last attacker and vanilla LandRandomPos are not exposed.
            if ticks.is_multiple_of(5)
                && let Some(at) = e.view().map(|v| v.position)
            {
                for _ in 0..10 {
                    let p = [
                        at[0] + random(41) as f64 - 20.,
                        at[1] + random(15) as f64 - 7.,
                        at[2] + random(41) as f64 - 20.,
                    ];
                    if items::distance(p, v.position) > items::distance(at, v.position)
                        && ai.walk_to(e, p, 1.5)
                    {
                        break;
                    }
                }
            }
        });
    }
}

pub fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(m), Ok(ai), Some(v)) = (mobs::require(), mob_ai::require(), mob.view()) else {
        return;
    };
    let mut s = State::load(mob);
    if mob.age() == Some(1)
        && let Ok(g) = mob_ai::require_goal_control()
    {
        for (kind, priority, speed, target) in [
            (native::SWIM, 0, 1., ""),
            (native::REVENGE, 1, 1., ""),
            (native::WANDER, 3, 1., ""),
            (native::LOOK_AT_ENTITY, 5, 6., "minecraft:player"),
            (native::LOOK_AROUND, 6, 1., ""),
        ] {
            g.add(mob, kind, priority, speed, target);
        }
    }
    if target(world, mob).is_none() {
        ai.set_target(world, mob, None);
        if random(120) == 0
            && let Some((id, _)) = items::nearest(world, mob, 32., |e| {
                prey(e.registry_id()) && e.is_attackable() == Some(true)
            })
        {
            ai.set_target(world, mob, Some(id));
        }
    }
    s.attack_delay = s.attack_delay.saturating_sub(1);
    s.rest_tick(
        ai.target(mob).is_some() || m.is_in_love(mob) == Some(true),
        v.motion.iter().map(|n| n * n).sum::<f64>() < 0.03,
    );
    match s.advance() {
        Some((Animation::Attack, 5)) => hit(world, mob),
        Some((Animation::Howl, 1)) => sound(
            world,
            mob,
            "alexsmobs:tasmanian_devil_roar",
            2.,
            "minecraft:entity_roar",
        ),
        _ => {}
    }
    if s.scare > 0 {
        scare(world, mob, s.scare);
        s.scare -= 1;
    }
    if s.rest != Rest::Awake {
        ai.stop(mob);
    }
    if let Ok(p) = mobs::require_presentation() {
        let pose = match (s.animation, s.rest) {
            (Some((Animation::Howl, _)), _) => "howl",
            (Some((Animation::Attack, _)), _) => "attack",
            (_, Rest::Sitting) => "sitting",
            (_, Rest::Basking) => "basking",
            _ => "",
        };
        p.set(world, mob, pose, "");
    }
    s.save(mob);
}

pub fn travel(mob: Entity<'_>) -> Option<[f64; 3]> {
    (State::load(mob).rest != Rest::Awake).then_some([0.; 3])
}

fn dropped(world: World<'_>, mob: Entity<'_>) -> Option<(i32, [f64; 3])> {
    let st = stacks::require().ok()?;
    items::nearest(world, mob, 9., |e| {
        e.age().is_some_and(|age| age > 30)
            && st
                .entity_stack(e)
                .and_then(|b| items::item(&b))
                .is_some_and(|id| edible_drop(&id))
    })
}

fn tempting(world: World<'_>, mob: Entity<'_>) -> Option<(i32, [f64; 3])> {
    items::nearest(world, mob, 10., |e| {
        e.registry_id() == "minecraft:player"
            && mobs::require().ok().and_then(|m| m.game_mode(e)) != Some(3)
            && [e.player_selected_slot(), Some(40)]
                .into_iter()
                .flatten()
                .any(|slot| {
                    e.player_inventory_item(slot)
                        .is_some_and(|id| howl_food(&id))
                })
    })
}

pub fn owns(key: u64) -> bool {
    matches!(key, MELEE | TEMPT | ITEMS)
}

pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(ai), Some(v)) = (mob_ai::require(), mob.view()) else {
        return false;
    };
    let mut s = State::load(mob);
    let selected = match key {
        MELEE => target(world, mob),
        TEMPT if ai.target(mob).is_none() => tempting(world, mob),
        ITEMS if ai.target(mob).is_none() && s.rest == Rest::Awake => dropped(world, mob),
        _ => None,
    };
    if key == TEMPT && phase == goal_phase::CAN_START && !s.can_tempt() {
        s.save(mob);
        return false;
    }
    match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => return selected.is_some(),
        goal_phase::STOP => {
            if key == TEMPT {
                s.tempt_delay = 100;
            }
            ai.stop(mob);
        }
        goal_phase::START | goal_phase::TICK => {
            if let Some((id, at)) = selected {
                let dist = items::distance(v.position, at);
                match key {
                    MELEE => {
                        s.rest = Rest::Awake;
                        ai.look_at(mob, at);
                        ai.walk_to(mob, at, 1.5);
                        if dist <= 1.5 && s.attack_delay == 0 {
                            s.attack_delay = 20;
                            if s.animation.is_none() {
                                s.animation = Some((Animation::Attack, 0));
                            }
                        }
                    }
                    TEMPT => {
                        if s.animation.is_none() {
                            s.rest = Rest::Awake;
                        }
                        ai.look_at(mob, at);
                        if dist < 2.5 {
                            ai.stop(mob);
                        } else {
                            ai.walk_to(mob, at, 1.1);
                        }
                    }
                    ITEMS => {
                        if dist * dist >= 2. {
                            ai.walk_to(mob, at, 1.);
                        } else if let (Ok(es), Ok(st), Ok(m)) =
                            (entities::require(), stacks::require(), mobs::require())
                        {
                            es.with_entity(world, id, |e| {
                                if let Some(b) = st.entity_stack(e)
                                    && let Some(item) = items::item(&b)
                                    && edible_drop(&item)
                                    && st.take_one(e, &b).is_some()
                                {
                                    if item == "minecraft:bone" {
                                        for _ in 0..3 {
                                            drop_item(world, v.position, "minecraft:bone_meal");
                                        }
                                        sound(
                                            world,
                                            mob,
                                            "minecraft:entity.skeleton.step",
                                            1.,
                                            "minecraft:eat",
                                        );
                                    } else {
                                        m.heal(mob, 5.);
                                        sound(
                                            world,
                                            mob,
                                            "minecraft:entity.fox.eat",
                                            1.,
                                            "minecraft:eat",
                                        );
                                    }
                                    ai.stop(mob);
                                }
                            });
                        }
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }
    s.save(mob);
    false
}

pub fn interact(click: &mut UseMob<'_>) -> UseResult {
    let (Some(mob), Some(player), Ok(m), Some(id)) = (
        click.mob,
        click.player,
        mobs::require(),
        click.stack.read().and_then(|b| items::item(&b)),
    ) else {
        return UseResult::Pass;
    };
    if click.stack.count() == 0 {
        return UseResult::Pass;
    }
    if howl_food(&id) {
        let mut s = State::load(mob);
        if !s.howl() {
            return UseResult::Pass;
        }
        if !click.creative {
            click.stack.shrink(1);
        }
        sound(
            click.world,
            mob,
            "minecraft:entity.fox.eat",
            1.,
            "minecraft:eat",
        );
        s.save(mob);
        UseResult::Success
    } else if meat(&id) && m.feed_breeding(mob, player, &mut click.stack) {
        UseResult::Success
    } else {
        UseResult::Pass
    }
}

pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    let (Ok(c), Ok(t)) = (content::require(), tags::require()) else {
        return false;
    };
    let p = check.position;
    let mut state = [0];
    !matches!(
        check.biome,
        "minecraft:sparse_jungle" | "minecraft:snowy_taiga" | "minecraft:grove"
    ) && !t.contains("worldgen/biome", "forge:is_cold/overworld", check.biome)
        && world.read(&[Pos { y: p.y - 1, ..p }], &mut state)
        && c.describe_state(state[0]).is_some_and(|s| {
            t.contains(
                "block",
                "minecraft:animals_spawnable_on",
                s.split('[').next().unwrap_or(&s),
            )
        })
        && world.raw_brightness(p, 0).is_some_and(|l| l > 8)
}

fn death(_: World<'_>, mob: Entity<'_>) {
    if let Ok(l) = mobs::require_loot() {
        l.select_default(mob, "alexsmobs:entities/tasmanian_devil");
    }
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    effects::require()?.require_mob_sounds()?;
    effects::require()?.require_game_events()?;
    mobs::require_presentation()?;
    stacks::require()?.require_pickup()?;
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
            carrier: "minecraft:wolf",
            attributes: &[
                ("minecraft:max_health", 14.),
                ("minecraft:follow_range", 32.),
                ("minecraft:movement_speed", 0.3_f32 as f64),
                ("minecraft:attack_damage", 2.),
            ],
        },
    )?;
    entities::require()
        .map_err(missing)?
        .mob_geometry(reg, KIND, [0.7, 0.8, 0.68], false, "")?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: BIOMES,
            category: SpawnCategory::Creature,
            weight: 10,
            min_count: 1,
            max_count: 2,
            location: SpawnLocation::OnGround,
            carrier_rules: false,
        },
        super::spawn_rule,
    )?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, KIND)?;
    for (key, priority) in [(MELEE, 1), (TEMPT, 2), (ITEMS, 3)] {
        ai.add_goal(
            reg,
            &Goal {
                kind: KIND,
                key,
                priority,
                controls: goal_control::MOVE | goal_control::LOOK,
            },
        )?;
    }
    m.add_breeding_goal(reg, KIND, 4, 1.)?;
    m.on_death(reg, KIND, death)?;
    interaction::require()
        .map_err(missing)?
        .on_use_mob(reg, KIND, super::pack2::use_mob)?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "alexsmobs:tasmanian_devil_idle",
        "alexsmobs:tasmanian_devil_hurt",
        "alexsmobs:tasmanian_devil_hurt",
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
    fn temptation_cooldown_expires_after_one_hundred_checks() {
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
    fn howl_duration_and_scare_refresh() {
        let mut s = State::default();
        assert!(s.howl());
        assert!(!s.howl());
        assert_eq!(s.rest, Rest::Sitting);
        assert_eq!(s.max_sit, 25);
        for tick in 0..40 {
            assert_eq!(s.advance(), Some((Animation::Howl, tick)));
            if tick > 3 {
                assert_eq!(s.scare, 40);
            }
            s.scare = s.scare.saturating_sub(1);
        }
        assert_eq!(s.animation, None);
        assert_eq!(s.scare, 39);
    }

    #[test]
    fn attack_lunge_adds_forward_motion_without_resetting_velocity() {
        let initial = [0.1, -0.3, 0.4];
        for (yaw, expected) in [
            (0., [0.1, -0.3, 0.42]),
            (90., [0.08, -0.3, 0.4]),
            (180., [0.1, -0.3, 0.38]),
            (-90., [0.12, -0.3, 0.4]),
        ] {
            let actual = attack_lunge(initial, yaw);
            for (a, b) in actual.into_iter().zip(expected) {
                assert!((a - b).abs() < 1e-8);
            }
        }
    }

    #[test]
    fn attack_and_food_rules() {
        let mut s = State {
            animation: Some((Animation::Attack, 0)),
            ..Default::default()
        };
        for tick in 0..8 {
            assert_eq!(s.advance(), Some((Animation::Attack, tick)));
        }
        assert_eq!(s.animation, None);
        assert!(edible_drop("minecraft:bone"));
        assert!(edible_drop("minecraft:rotten_flesh"));
        assert!(!edible_drop("minecraft:apple"));
        assert!(prey("minecraft:rabbit"));
        assert!(!prey("minecraft:pig"));
    }
}
