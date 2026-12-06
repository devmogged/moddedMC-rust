//! Desert species from Alex's Mobs 1.22.9.
use super::{MobNbt, mob_nbt, random};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, World, WorldExtension},
    effects,
    entities::{self, EntitiesExtension, Entity},
    interaction::{self, UseMob, UseResult},
    items::{self, Item},
    mob_ai::{self, Goal, goal_control, goal_phase},
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    stacks, tags,
};

pub const ROADRUNNER: &str = "alexsmobs:roadrunner";
pub const RATTLESNAKE: &str = "alexsmobs:rattlesnake";
pub const COMBAT: u64 = 3;
pub const FEATHERS: u64 = 4;
pub const CURL: u64 = 5;
pub const PREY_TARGET: u64 = 7;
pub const JERBOA_TARGET: u64 = 8;
pub const RETALIATION_TARGET: u64 = 9;
pub const PLAYER_TARGET: u64 = 10;
pub const PRESENTATION: u64 = 0x414d_5649;
const FEATHER: &str = "alexsmobs:roadrunner_feather";
const ROAD_SPEED: f64 = 0.45_f32 as f64;
const MEEP_SPEED: f64 = 1.;
const PASSIVE_SAMPLE_TICKS: i64 = 20;
// Forge's common biome tags are named c:* in the current engine.
const BIOMES: &str = concat!(
    "#minecraft:is_badlands|#c:is_dry/overworld&#c:is_hot/overworld&#c:is_sandy",
    "|#forge:is_dry/overworld&#forge:is_hot/overworld&#forge:is_sandy",
    "|terralith:ancient_sands|terralith:desert_canyon|terralith:desert_oasis",
    "|terralith:desert_spires|terralith:red_oasis|terralith:sandstone_valley",
    "|terralith:warped_mesa|terralith:white_mesa"
);

pub fn require() -> Result<(), InterfaceUnavailable> {
    let content = content::require()?;
    for extension in [
        WorldExtension::RawBrightness,
        WorldExtension::DescribeState,
        WorldExtension::Raycast,
        WorldExtension::FluidId,
    ] {
        content.require_extension(extension)?;
    }
    entities::require()?.require_extension(EntitiesExtension::Attackable)?;
    entities::require()?.require_extension(EntitiesExtension::Senses)?;
    effects::require()?.require_effect_veto()?;
    effects::require()?.require_game_events()?;
    effects::require()?.require_mob_sounds()?;
    stacks::require()?;
    tags::require()?;
    mobs::require_storage()?;
    mobs::require_lifecycle()?;
    mobs::require()?.require_extension(mobs::MobsExtension::LogicalBreeding)?;
    stacks::require_inspection()?;
    mob_ai::require_goal_control()?;
    Ok(())
}

pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    let floor = Pos {
        y: check.position.y - 1,
        ..check.position
    };
    let mut states = [0];
    let (Ok(content), Ok(tags)) = (content::require(), tags::require()) else {
        return false;
    };
    if !world.read(&[floor], &mut states) {
        return false;
    }
    let Some(state) = content.describe_state(states[0]) else {
        return false;
    };
    let block = state.split('[').next().unwrap_or(&state);
    let Some(tag) = spawn_floor_tag(check.kind) else {
        return false;
    };
    let valid_floor = tags.contains("block", tag, block);
    valid_floor
        && world
            .raw_brightness(check.position, 0)
            .is_some_and(|light| light > 8)
}

fn spawn_floor_tag(kind: &str) -> Option<&'static str> {
    match kind {
        ROADRUNNER => Some("alexsmobs:roadrunner_spawns"),
        RATTLESNAKE => Some("alexsmobs:rattlesnake_spawns"),
        _ => None,
    }
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let mobs = mobs::require().map_err(missing)?;
    let ai = mob_ai::require().map_err(missing)?;
    let items = items::require().map_err(missing)?;
    for (id, name, carrier) in [
        (FEATHER, "Roadrunner Feather", "minecraft:feather"),
        (
            "alexsmobs:rattlesnake_rattle",
            "Rattlesnake Rattle",
            "minecraft:rabbit_foot",
        ),
    ] {
        items.add_item(
            reg,
            &Item {
                id,
                display_name: name,
                carrier,
                model: if id == FEATHER {
                    "minecraft:item/feather"
                } else {
                    "minecraft:item/rabbit_foot"
                },
            },
        )?;
    }
    // Keep the native movement controller, but install the release's goal set
    // without the chicken/rabbit carrier's breeding and temptation goals.
    for (kind, carrier, speed, attack, weight, min_count, max_count) in [
        (ROADRUNNER, "minecraft:chicken", ROAD_SPEED, 1., 9, 2, 2),
        (
            RATTLESNAKE,
            "minecraft:rabbit",
            0.28_f32 as f64,
            2.,
            12,
            1,
            2,
        ),
    ] {
        let mut attributes = vec![
            ("minecraft:max_health", 8.),
            ("minecraft:attack_damage", attack),
            ("minecraft:movement_speed", speed),
        ];
        if kind == ROADRUNNER {
            attributes.push(("minecraft:follow_range", 10.));
        }
        mobs.add_mob(
            reg,
            &Mob {
                id: kind,
                carrier,
                attributes: &attributes,
            },
        )?;
        let (ambient, hurt, step) = if kind == ROADRUNNER {
            (
                "alexsmobs:roadrunner_idle",
                "alexsmobs:roadrunner_hurt",
                "minecraft:entity.chicken.step",
            )
        } else {
            ("", "alexsmobs:rattlesnake_hurt", "")
        };
        effects::require()
            .map_err(missing)?
            .mob_sounds(reg, kind, ambient, hurt, hurt, step)?;
        ai.replace_goals(reg, kind)?;
        mobs.add_breeding_goal(reg, kind, 2, 1.)?;
        interaction::require()
            .map_err(missing)?
            .on_use_mob(reg, kind, super::pack2::use_mob)?;
        if kind == ROADRUNNER {
            effects::require().map_err(missing)?.alternate_mob_sounds(
                reg,
                kind,
                "meep",
                super::config::seasons().april_fools,
                2000,
                "alexsmobs:roadrunner_meep",
                "",
            )?;
            // EntityRoadrunner.java:125-144: feathers, never chicken eggs.
            mobs::require_lifecycle().map_err(missing)?.configure(
                reg,
                kind,
                mobs::carrier_behavior::EGG_LAYING | mobs::carrier_behavior::FLUTTER,
                Some(super::pack5::lifecycle_tick),
                None,
            )?;
        } else {
            mobs::require_lifecycle().map_err(missing)?.configure(
                reg,
                kind,
                0,
                Some(super::pack5::lifecycle_tick),
                Some(super::pack5::lifecycle_travel),
            )?;
        }
        // One entry avoids double weighting overlapping biome alternatives.
        mobs.add_spawn(
            reg,
            &Spawn {
                kind,
                biomes: BIOMES,
                category: SpawnCategory::Creature,
                weight,
                min_count,
                max_count,
                location: SpawnLocation::OnGround,
                carrier_rules: false,
            },
            super::spawn_rule,
        )?;
        ai.add_goal(
            reg,
            &Goal {
                kind,
                key: COMBAT,
                priority: 1,
                controls: goal_control::MOVE | goal_control::LOOK,
            },
        )?;
        for (key, priority) in [
            (PREY_TARGET, 1),
            (JERBOA_TARGET, 2),
            (RETALIATION_TARGET, if kind == ROADRUNNER { 2 } else { 3 }),
            (PLAYER_TARGET, 4),
        ] {
            if kind == ROADRUNNER && matches!(key, JERBOA_TARGET | PLAYER_TARGET) {
                continue;
            }
            ai.add_goal(
                reg,
                &Goal {
                    kind,
                    key,
                    priority,
                    controls: goal_control::TARGET,
                },
            )?;
        }
        if kind == ROADRUNNER {
            ai.add_goal(
                reg,
                &Goal {
                    kind,
                    key: PRESENTATION,
                    priority: 0,
                    controls: 0,
                },
            )?;
        }
    }
    ai.add_goal(
        reg,
        &Goal {
            kind: ROADRUNNER,
            key: FEATHERS,
            priority: 0,
            controls: 0,
        },
    )?;
    ai.add_goal(
        reg,
        &Goal {
            kind: RATTLESNAKE,
            key: CURL,
            priority: 2,
            controls: 0,
        },
    )?;
    for kind in [
        ROADRUNNER,
        super::pack2::CROCODILE,
        super::pack2::BEAR,
        super::pack2::CROW,
    ] {
        ai.on_hurt(reg, kind, super::hurt_veto)?;
    }
    effects::require()
        .map_err(missing)?
        .on_effect(reg, RATTLESNAKE, super::effect_veto)?;
    Ok(())
}

fn breeding_food(kind: &str, id: &str, edible: bool, tagged: impl Fn(&str, &str) -> bool) -> bool {
    match kind {
        ROADRUNNER => tagged("alexsmobs:roadrunner_breedables", id),
        RATTLESNAKE => {
            edible
                && (super::snow_leopard::meat(id)
                    || tagged("minecraft:meat", id)
                    || tagged("c:foods/meat", id))
        }
        _ => false,
    }
}

pub(super) fn interact(click: &mut UseMob<'_>) -> UseResult {
    let (Some(mob), Some(player), Ok(m)) = (click.mob, click.player, mobs::require()) else {
        return UseResult::Pass;
    };
    let Some(kind) = m.kind(mob) else {
        return UseResult::Pass;
    };
    let Some(raw) = click.stack.read() else {
        return UseResult::Pass;
    };
    let Some(id) = super::pack2_items::item(&raw) else {
        return UseResult::Pass;
    };
    let edible = stacks::require_inspection()
        .ok()
        .and_then(|s| s.food(&raw))
        .is_some();
    if breeding_food(kind, &id, edible, super::pack2_items::tagged) {
        if m.feed_breeding(mob, player, &mut click.stack) {
            UseResult::Success
        } else {
            UseResult::Pass
        }
    } else if m.is_breeding_food(mob, &id) {
        // Prevent seeds/carrots accepted solely by the vanilla carrier.
        UseResult::Fail
    } else {
        UseResult::Pass
    }
}

pub(super) fn install_native_goals(mob: Entity<'_>, kind: &str) {
    if mob.age() != Some(1) {
        return;
    }
    let Ok(g) = mob_ai::require_goal_control() else {
        return;
    };
    use mob_ai::native_goal_kind as native;
    for (goal, priority, speed, target) in [
        (native::SWIM, 0, 1., ""),
        (native::FOLLOW_PARENT, 4, 1.1, ""),
        (native::WANDER, 5, 1., ""),
        (
            native::LOOK_AT_ENTITY,
            6,
            if kind == ROADRUNNER { 6. } else { 15. },
            "minecraft:player",
        ),
        (native::LOOK_AROUND, 7, 1., ""),
    ] {
        g.add(mob, goal, priority, speed, target);
    }
    if kind == ROADRUNNER {
        g.add(mob, native::ESCAPE_DANGER, 1, 1.1, "");
    }
}

fn roadrunner_fall_motion(on_ground: bool, mut motion: [f64; 3]) -> Option<[f64; 3]> {
    if on_ground || motion[1] >= 0. {
        return None;
    }
    motion[1] *= 0.8;
    Some(motion)
}

pub(super) fn roadrunner_tick(mob: Entity<'_>) {
    install_native_goals(mob, ROADRUNNER);
    // EntityRoadrunner.aiStep damps downward motion after native travel.
    if let Some(view) = mob.view()
        && let Some(motion) = roadrunner_fall_motion(view.on_ground, view.motion)
    {
        mob.change(&entities::EntityChange {
            mask: entities::SET_MOTION,
            motion,
            ..Default::default()
        });
    }
}

pub(super) fn roadrunner_immune(damage: &str) -> bool {
    matches!(
        damage,
        "minecraft:cactus" | "minecraft:falling_anvil" | "minecraft:fall"
    )
}

// The SDK dispatches one pre-damage handler per mod, across registered kinds.
fn distance_sq(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum()
}

fn follow_range(mob: Entity<'_>, kind: &str) -> f64 {
    mob.attribute_value("minecraft:follow_range")
        .unwrap_or(if kind == ROADRUNNER { 10. } else { 16. })
}

fn visible(world: World<'_>, mob: Entity<'_>, target: Entity<'_>) -> Option<bool> {
    let mut from = mob.view()?.position;
    from[1] += mob.eye_height()?;
    let mut to = target.view()?.position;
    to[1] += target.eye_height()?;
    let (block, hit) = world.raycast(from, to, Some(mob.id()))?;
    Some(block.is_none() || hit == Some(target.id()))
}

const ALERT: &str = "alexsmobs:roadrunner_alert";

// The released HurtByTargetGoal.setAlertOthers calls idle members of the same
// species. Keep the pending alert separate from the feather/attack state.
fn alert_others(world: World<'_>, mob: Entity<'_>, attacker: i32) {
    let (Ok(entities), Ok(mobs), Ok(ai), Some(body), Some(now)) = (
        entities::require(),
        mobs::require(),
        mob_ai::require(),
        mob.body(),
        world.game_time(),
    ) else {
        return;
    };
    let range = follow_range(mob, ROADRUNNER);
    entities.with_entity(world, attacker, |target| {
        let Some(uuid) = mobs.uuid(target) else {
            return;
        };
        let data = MobNbt::from([
            ("Target".into(), fastnbt::Value::Int(attacker)),
            (
                "Uuid".into(),
                fastnbt::Value::ByteArray(fastnbt::ByteArray::new(
                    uuid.into_iter().map(|b| b as i8).collect(),
                )),
            ),
            ("Until".into(), fastnbt::Value::Long(now + 100)),
        ]);
        let Ok(bytes) = fastnbt::to_bytes(&data) else {
            return;
        };
        for id in entities.entities_matching(
            world,
            [body.min[0] - range, body.min[1] - 10., body.min[2] - range],
            [body.max[0] + range, body.max[1] + 10., body.max[2] + range],
            mob.id(),
            0,
        ) {
            if id == attacker {
                continue;
            }
            entities.with_entity(world, id, |ally| {
                if mobs.kind(ally) == Some(ROADRUNNER)
                    && ally.flags() & entities::ENTITY_ALIVE != 0
                    && ai.target(ally).is_none()
                    && !mobs.allied(ally, target)
                {
                    ally.set_data(ALERT, &bytes);
                }
            });
        }
    });
}

fn alerted_target(world: World<'_>, mob: Entity<'_>) -> Option<i32> {
    use fastnbt::Value;
    let data: MobNbt = fastnbt::from_bytes(&mob.data(ALERT)?).ok()?;
    let (Some(Value::Int(id)), Some(Value::ByteArray(uuid)), Some(Value::Long(until))) =
        (data.get("Target"), data.get("Uuid"), data.get("Until"))
    else {
        return None;
    };
    if world.game_time()? >= *until {
        mob.set_data(ALERT, &[]);
        return None;
    }
    let (entities, mobs) = (entities::require().ok()?, mobs::require().ok()?);
    entities
        .with_entity(world, *id, |target| {
            let actual = mobs.uuid(target)?;
            (actual.iter().map(|b| *b as i8).eq(uuid.iter().copied())
                && target.is_attackable() == Some(true)
                && !mobs.allied(mob, target))
            .then_some(*id)
        })
        .flatten()
}

#[derive(Clone, Copy, Default)]
struct TargetSearch {
    prey: bool,
    jerboa: bool,
    player: bool,
}

impl TargetSearch {
    fn priority(
        self,
        kind: &str,
        other: Option<&str>,
        carrier: &str,
        player: bool,
        distance: f64,
    ) -> Option<u8> {
        if kind == ROADRUNNER {
            return (self.prey && other == Some(RATTLESNAKE)).then_some(1);
        }
        if self.prey && other.is_none() && carrier == "minecraft:rabbit" {
            Some(1)
        } else if self.jerboa && other == Some("alexsmobs:jerboa") {
            Some(2)
        } else if self.player && player && distance < 4. {
            Some(4)
        } else {
            None
        }
    }
}

fn retaliation_priority(
    kind: &str,
    other: Option<&str>,
    carrier: &str,
    universal_anger: bool,
) -> Option<u8> {
    // Vanilla HurtByTargetGoal.canUse rejects player hits under universal anger.
    if carrier == "minecraft:player" && universal_anger {
        return None;
    }
    if kind == ROADRUNNER {
        (other != Some(RATTLESNAKE) && carrier != "minecraft:player").then_some(2)
    } else {
        Some(3)
    }
}

// HurtByTargetGoal uses an unrestricted combat condition with sight and
// invisibility testing disabled. It does not search a nearby entity box.
fn retaliation_candidate(
    world: World<'_>,
    mob: Entity<'_>,
    kind: &str,
    id: i32,
) -> Option<(i32, u8)> {
    let (entities, mobs) = (entities::require().ok()?, mobs::require().ok()?);
    if id == mob.id() {
        return None;
    }
    entities
        .with_entity(world, id, |target| {
            if target.is_attackable() != Some(true)
                || matches!(mobs.game_mode(target), Some(1 | 3))
                || mobs.allied(mob, target)
            {
                return None;
            }
            let carrier = target.registry_id();
            let universal_anger = carrier == "minecraft:player"
                && mobs.boolean_gamerule(world, "minecraft:universal_anger") == Some(true);
            Some((
                id,
                retaliation_priority(kind, mobs.kind(target), carrier, universal_anger)?,
            ))
        })
        .flatten()
}

fn choose_target(
    world: World<'_>,
    mob: Entity<'_>,
    kind: &str,
    search: TargetSearch,
) -> Option<(i32, u8)> {
    let (Ok(mobs), Ok(entities), Some(view)) = (mobs::require(), entities::require(), mob.view())
    else {
        return None;
    };
    let [x, y, z] = view.position;
    let range = follow_range(mob, kind);
    let mut best = None;
    let mut best_dist = range * range;
    let mut best_priority = u8::MAX;
    for id in entities.entities_matching(
        world,
        [x - range, y - range, z - range],
        [x + range, y + range, z + range],
        mob.id(),
        0,
    ) {
        let candidate = entities
            .with_entity(world, id, |target| {
                let other = target.view()?;
                let dist = distance_sq(view.position, other.position);
                let mode = mobs.game_mode(target);
                if matches!(mode, Some(1 | 3)) {
                    return None;
                }
                let player = matches!(mode, Some(0 | 2));
                let other_kind = mobs.kind(target);
                if target.is_attackable() != Some(true) || mobs.allied(mob, target) {
                    return None;
                }
                let priority =
                    search.priority(kind, other_kind, target.registry_id(), player, dist)?;
                if priority == 4 && baby(mob) {
                    return None;
                }
                (visible(world, mob, target) == Some(true)).then_some((priority, dist))
            })
            .flatten();
        if let Some((priority, dist)) = candidate
            && dist < range * range
            && (priority < best_priority || (priority == best_priority && dist < best_dist))
        {
            best_dist = dist;
            best_priority = priority;
            best = Some((id, priority));
        }
    }
    best
}

// Saved countdown and attack timing. The attack is transient and cleared on goal stop/start.
#[derive(Clone, Copy, Default)]
struct State {
    feathers: u32,
    attack_at: i64,
    next_attack: i64,
    pending_target: Option<i32>,
    passive_sample_at: i64,
    juvenile_ticks: u32,
    meep: bool,
    curl: CurlState,
    rattle_ticks: u8,
    short_target: bool,
    last_hit: i32,
    pending_hit: Option<i32>,
    retaliating: bool,
    unseen: u16,
}

impl State {
    fn clear_active_target(&mut self) {
        // A higher-priority goal's CAN_START runs before the displaced
        // goal's STOP. Do not discard the replacement's pending candidate.
        self.short_target = false;
        self.retaliating = false;
        self.unseen = 0;
        self.attack_at = 0;
        self.next_attack = 0;
    }

    fn fresh_hit(&self, hit: i32) -> bool {
        self.last_hit != hit
    }

    fn remember_visibility(&mut self, seen: bool) -> bool {
        self.unseen = if seen {
            0
        } else {
            self.unseen.saturating_add(1)
        };
        // TargetGoal compares against reducedTickDelay(300/60).
        self.unseen <= if self.retaliating { 150 } else { 30 }
    }
}

// EntityRattlesnake has independent curled/rattling flags and a tick counter.
// Preserve the old mode byte for saved-state inspection and presentation.
#[derive(Clone, Copy, Default)]
struct CurlState {
    mode: u8,
    elapsed: i64,
    target: Option<i32>,
    duration: u32,
    rattling: bool,
}

const CURLED: u8 = 1;
const WARNING: u8 = 2;

impl CurlState {
    fn set_curled(&mut self, curled: bool) {
        self.mode = if !curled {
            0
        } else if self.rattling {
            WARNING
        } else {
            CURLED
        };
    }

    fn set_rattling(&mut self, rattling: bool) {
        self.rattling = rattling;
        self.set_curled(self.mode != 0);
    }

    fn warn(&mut self) {
        self.set_rattling(true);
        self.set_curled(true);
        self.elapsed = 0;
    }

    fn stop_warning(&mut self) {
        self.target = None;
        self.set_rattling(false);
    }

    fn tick(&mut self, has_target: bool) {
        if self.mode != 0 && !self.rattling {
            self.elapsed += 1;
            let limit = if self.duration == 0 {
                75
            } else {
                self.duration
            };
            if self.elapsed > i64::from(limit) {
                self.set_curled(false);
                self.elapsed = 0;
                self.duration = 75 + random(50) as u32;
            }
        }
        if has_target {
            self.set_curled(false);
        } else if self.rattling {
            self.set_curled(true);
        } else if self.mode == 0 && random(500) == 0 {
            self.duration = 300 + random(250) as u32;
            self.set_curled(true);
        }
    }
}
impl State {
    fn decode(bytes: &[u8]) -> Self {
        if !matches!(bytes.len(), 20 | 24 | 37 | 54 | 56 | 67 | 68) {
            return Self::default();
        }
        Self {
            feathers: u32::from_le_bytes(bytes[..4].try_into().unwrap()),
            attack_at: i64::from_le_bytes(bytes[4..12].try_into().unwrap()),
            next_attack: i64::from_le_bytes(bytes[12..20].try_into().unwrap()),
            pending_target: bytes
                .get(20..24)
                .map(|id| i32::from_le_bytes(id.try_into().unwrap()))
                .filter(|id| *id >= 0),
            passive_sample_at: bytes
                .get(24..32)
                .map_or(0, |at| i64::from_le_bytes(at.try_into().unwrap())),
            juvenile_ticks: bytes
                .get(32..36)
                .map_or(0, |ticks| u32::from_le_bytes(ticks.try_into().unwrap())),
            meep: bytes.get(36) == Some(&1),
            curl: CurlState {
                mode: bytes.get(37).copied().unwrap_or(0),
                // Old layouts stored an absolute game-time deadline here.
                elapsed: if bytes.len() == 68 {
                    i64::from_le_bytes(bytes[38..46].try_into().unwrap()).clamp(0, 550)
                } else {
                    0
                },
                target: bytes
                    .get(46..50)
                    .map(|v| i32::from_le_bytes(v.try_into().unwrap()))
                    .filter(|id| *id >= 0),
                duration: bytes
                    .get(50..54)
                    .map_or(0, |v| u32::from_le_bytes(v.try_into().unwrap())),
                rattling: if bytes.len() == 68 {
                    bytes[67] == 1
                } else {
                    bytes.get(37) == Some(&WARNING) || bytes.get(55) == Some(&1)
                },
            },
            rattle_ticks: bytes.get(54).copied().filter(|n| *n <= 50).unwrap_or(0),
            short_target: bytes.get(55) == Some(&1),
            last_hit: bytes
                .get(56..60)
                .map_or(0, |v| i32::from_le_bytes(v.try_into().unwrap())),
            pending_hit: bytes
                .get(60..64)
                .map(|v| i32::from_le_bytes(v.try_into().unwrap()))
                .filter(|v| *v >= 0),
            retaliating: bytes.get(64) == Some(&1),
            unseen: bytes
                .get(65..67)
                .map_or(0, |v| u16::from_le_bytes(v.try_into().unwrap())),
        }
    }
    fn encode(self) -> [u8; 68] {
        let mut bytes = [0; 68];
        bytes[..4].copy_from_slice(&self.feathers.to_le_bytes());
        bytes[4..12].copy_from_slice(&self.attack_at.to_le_bytes());
        bytes[12..20].copy_from_slice(&self.next_attack.to_le_bytes());
        bytes[20..24].copy_from_slice(&self.pending_target.unwrap_or(-1).to_le_bytes());
        bytes[24..32].copy_from_slice(&self.passive_sample_at.to_le_bytes());
        bytes[32..36].copy_from_slice(&self.juvenile_ticks.to_le_bytes());
        bytes[36] = u8::from(self.meep);
        bytes[37] = self.curl.mode;
        bytes[38..46].copy_from_slice(&self.curl.elapsed.to_le_bytes());
        bytes[46..50].copy_from_slice(&self.curl.target.unwrap_or(-1).to_le_bytes());
        bytes[50..54].copy_from_slice(&self.curl.duration.to_le_bytes());
        bytes[54] = self.rattle_ticks;
        bytes[55] = u8::from(self.short_target);
        bytes[56..60].copy_from_slice(&self.last_hit.to_le_bytes());
        bytes[60..64].copy_from_slice(&self.pending_hit.unwrap_or(-1).to_le_bytes());
        bytes[64] = u8::from(self.retaliating);
        bytes[65..67].copy_from_slice(&self.unseen.to_le_bytes());
        bytes[67] = u8::from(self.curl.rattling);
        bytes
    }
}

fn read_state(mobs: mobs::Mobs, mob: Entity<'_>) -> State {
    mobs.state(mob)
        .map_or_else(State::default, |data| State::decode(&data))
}

fn visual_state(kind: &str, state: State, now: i64) -> (&'static str, &'static str) {
    // Both attacks begin a twenty-tick cooldown in the simulation. The source
    // roadrunner ramps its bite for five ticks and then releases over five,
    // while the rattlesnake's Citadel bite animation lasts twenty ticks.
    let bite_age = now.saturating_sub(state.next_attack.saturating_sub(20));
    let biting = state.next_attack > 0 && now < state.next_attack && bite_age >= 0;
    if kind == ROADRUNNER {
        let pose = if biting && bite_age < 10 { "bite" } else { "" };
        return (pose, if state.meep { "meep" } else { "" });
    }
    let pose = if biting {
        "bite"
    } else {
        match state.curl.mode {
            WARNING => "rattle",
            CURLED => "curl",
            _ => "",
        }
    };
    (pose, "")
}

fn feather_interval() -> u32 {
    24000 + random(24000) as u32
}

fn is_baby(nbt: &MobNbt) -> bool {
    juvenile_ticks(nbt) > 0
}

fn juvenile_ticks(nbt: &MobNbt) -> u32 {
    match nbt.get("Age") {
        Some(fastnbt::Value::Int(age)) if *age < 0 => age.unsigned_abs(),
        _ => 0,
    }
}

fn append_name(component: &fastnbt::Value, text: &mut String) {
    use fastnbt::Value;
    match component {
        Value::String(value) => text.push_str(value),
        Value::List(values) => {
            for value in values {
                append_name(value, text);
            }
        }
        Value::Compound(value) => {
            if let Some(literal) = value.get("text") {
                append_name(literal, text);
            }
            if let Some(extra) = value.get("extra") {
                append_name(extra, text);
            }
        }
        _ => {}
    }
}

fn meep_name(nbt: &MobNbt) -> bool {
    let mut name = String::new();
    if let Some(component) = nbt.get("CustomName") {
        append_name(component, &mut name);
    }
    meep_text(&name)
}

fn meep_text(name: &str) -> bool {
    let mut chars = name.chars();
    let mut plain = String::new();
    while let Some(ch) = chars.next() {
        if ch == '§' {
            chars.next();
        } else {
            plain.push(ch);
        }
    }
    plain.to_lowercase().contains("meep")
}

fn meep_trail(meep: bool, grounded: bool, wet: bool, motion: [f64; 3]) -> bool {
    meep && grounded && !wet && motion.into_iter().map(|v| v * v).sum::<f64>() > 0.03
}

fn roadrunner_trail(world: World<'_>, mob: Entity<'_>, meep: bool) {
    let (Some(v), Ok(fx)) = (mob.view(), effects::require()) else {
        return;
    };
    let [x, y, z] = v.position.map(|n| n.floor() as i32);
    let wet = matches!(
        world.fluid_id(Pos { x, y, z }).as_deref(),
        Some("minecraft:water" | "minecraft:flowing_water")
    );
    if !meep_trail(meep, v.on_ground, wet, v.motion) {
        return;
    }
    let angle = f64::from(v.yaw).to_radians();
    let (sin, cos) = angle.sin_cos();
    let back = 1.2 - random(700) as f64 / 1000.;
    for _ in 0..2 {
        for side in [-0.2, 0.2] {
            fx.particles(
                world,
                "minecraft:campfire_cosy_smoke",
                [
                    v.position[0] + sin * back + cos * side,
                    v.position[1] + random(200) as f64 / 1000.,
                    v.position[2] - cos * back + sin * side,
                ],
                [0.; 3],
                0.,
                1,
            );
        }
    }
}

fn baby(mob: Entity<'_>) -> bool {
    mobs::require_lifecycle()
        .ok()
        .and_then(|lifecycle| lifecycle.age(mob))
        .map_or_else(|| mob_nbt(mob).as_ref().is_some_and(is_baby), |age| age < 0)
}

pub(super) fn mob_sound(world: World<'_>, mob: Entity<'_>, sound: &str, volume: f32) {
    if let (Ok(api), Some(view)) = (effects::require(), mob.view()) {
        let base = if baby(mob) { 1.5 } else { 1. };
        let pitch = base + (random(1000) as f32 - random(1000) as f32) * 0.0002;
        api.play_sound(
            world,
            view.position,
            sound,
            effects::SOUND_NEUTRAL,
            volume,
            pitch,
        );
    }
}

// Gazelle still dispatches the release hurt sound from the accepted-damage hook.
pub fn hurt_sound(world: World<'_>, mob: Entity<'_>, kind: &str) {
    if kind == super::GAZELLE {
        mob_sound(world, mob, "alexsmobs:gazelle_hurt", 1.);
    }
}

// EntityRattlesnake.tick: first active tick, then every 51 rattling ticks.
fn rattle_due(counter: &mut u8) -> bool {
    let due = *counter == 0;
    *counter = (*counter + 1) % 51;
    due
}

fn rattle_tick(world: World<'_>, mob: Entity<'_>, state: &mut State) {
    if rattle_due(&mut state.rattle_ticks) {
        if let (Ok(api), Some(view)) = (effects::require(), mob.view()) {
            api.emit_game_event(
                world,
                "minecraft:entity_roar",
                view.position,
                Some(mob.id()),
            );
        }
        mob_sound(world, mob, "alexsmobs:rattlesnake_loop", 0.5);
    }
}

// The release reads the base attack attribute, not its effective value with
// Strength/Weakness modifiers. The storage interface already exposes this NBT.
fn attack_base(nbt: &MobNbt) -> Option<f32> {
    let fastnbt::Value::List(attributes) = nbt.get("attributes")? else {
        return None;
    };
    attributes.iter().find_map(|entry| {
        let fastnbt::Value::Compound(attribute) = entry else {
            return None;
        };
        if !matches!(attribute.get("id"), Some(fastnbt::Value::String(id)) if id == "minecraft:attack_damage") {
            return None;
        }
        match attribute.get("base") {
            Some(fastnbt::Value::Double(value)) if value.is_finite() && *value >= 0. => {
                Some(*value as f32)
            }
            _ => None,
        }
    })
}

fn feather_due(state: &mut State) -> bool {
    if state.feathers == 0 {
        state.feathers = feather_interval();
    }
    if state.juvenile_ticks > 0 {
        state.juvenile_ticks -= 1;
        return false;
    }
    state.feathers -= 1;
    state.feathers == 0
}

fn feather_tick(world: World<'_>, mob: Entity<'_>, mobs: mobs::Mobs) {
    let mut state = read_state(mobs, mob);
    let Some(now) = world.game_time() else {
        return;
    };
    // Sample the native age and name once per second, preserving the feather
    // timer across maturity. Fall back to saved state for non-ageable carriers.
    if state.passive_sample_at <= now || state.passive_sample_at > now + PASSIVE_SAMPLE_TICKS {
        let Ok(lifecycle) = mobs::require_lifecycle() else {
            return;
        };
        let age = lifecycle.age(mob);
        let name = lifecycle.name(mob);
        let fallback = if age.is_none() || name.is_none() {
            mob_nbt(mob)
        } else {
            None
        };
        if (age.is_none() || name.is_none()) && fallback.is_none() {
            return;
        }
        state.passive_sample_at = now + PASSIVE_SAMPLE_TICKS;
        state.juvenile_ticks = age.map_or_else(
            || fallback.as_ref().map_or(0, juvenile_ticks),
            |age| if age < 0 { age.unsigned_abs() } else { 0 },
        );
        let meep = name
            .as_deref()
            .map_or_else(|| fallback.as_ref().is_some_and(meep_name), meep_text)
            || crate::config::seasons().april_fools;
        if meep != state.meep
            && let Ok(health) = mobs::require_health()
            && health.set_attribute(
                mob,
                "minecraft:movement_speed",
                if meep { MEEP_SPEED } else { ROAD_SPEED },
            )
        {
            state.meep = meep;
        }
    }
    if feather_due(&mut state) {
        let stack = std::collections::HashMap::from([
            ("id", fastnbt::Value::String(FEATHER.to_owned())),
            ("count", fastnbt::Value::Int(1)),
        ]);
        if let (Ok(api), Ok(bytes), Some(view)) =
            (stacks::require(), fastnbt::to_bytes(&stack), mob.view())
        {
            api.spawn(world, view.position, [0.; 3], &bytes);
        }
        state.feathers = feather_interval();
    }
    if state.meep {
        roadrunner_trail(world, mob, state.meep);
    }
    mobs.set_state(mob, &state.encode());
}

fn bite(kind: &str, target_kind: Option<&str>, baby: bool, base: f32) -> (f32, Option<u8>) {
    if kind == ROADRUNNER {
        (2., None)
    } else if target_kind == Some(ROADRUNNER) {
        (1., None)
    } else if baby {
        (base * 2., Some(4))
    } else {
        (base, Some(2))
    }
}

fn warnable(kind: Option<&str>, mode: Option<i32>) -> bool {
    kind == Some(ROADRUNNER) || matches!(mode, Some(0 | 2))
}

fn warning_position(world: World<'_>, mob: Entity<'_>, id: i32) -> Option<[f64; 3]> {
    let (Ok(mobs), Ok(entities), Some(view)) = (mobs::require(), entities::require(), mob.view())
    else {
        return None;
    };
    entities
        .with_entity(world, id, |target| {
            if target.is_attackable() != Some(true)
                || !warnable(mobs.kind(target), mobs.game_mode(target))
            {
                return None;
            }
            let position = target.view()?.position;
            (distance_sq(view.position, position) < 25.).then_some(position)
        })
        .flatten()
}

fn nearest_warning(world: World<'_>, mob: Entity<'_>) -> Option<i32> {
    let (Ok(entities), Some(view)) = (entities::require(), mob.view()) else {
        return None;
    };
    let [x, y, z] = view.position;
    entities
        .entities_matching(
            world,
            [x - 5., y - 5., z - 5.],
            [x + 5., y + 5., z + 5.],
            mob.id(),
            0,
        )
        .into_iter()
        .filter_map(|id| {
            let position = warning_position(world, mob, id)?;
            Some((id, distance_sq(view.position, position)))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(id, _)| id)
}

fn curl_goal(
    phase: u32,
    world: World<'_>,
    mob: Entity<'_>,
    mobs: mobs::Mobs,
    ai: mob_ai::MobAi,
) -> bool {
    let mut state = read_state(mobs, mob);
    match phase {
        goal_phase::CAN_START => {
            let restored = state
                .curl
                .target
                .filter(|id| warning_position(world, mob, *id).is_some());
            let Some(target) = restored.or_else(|| {
                (random(20) == 0)
                    .then(|| nearest_warning(world, mob))
                    .flatten()
            }) else {
                return false;
            };
            state.curl.target = Some(target);
            mobs.set_state(mob, &state.encode());
            true
        }
        goal_phase::CONTINUE => {
            ai.target(mob).is_none()
                && state
                    .curl
                    .target
                    .and_then(|id| warning_position(world, mob, id))
                    .is_some()
        }
        goal_phase::TICK => {
            if let Some(position) = state
                .curl
                .target
                .and_then(|id| warning_position(world, mob, id))
            {
                state.curl.warn();
                ai.look_at(mob, position);
                mobs.set_state(mob, &state.encode());
            }
            false
        }
        goal_phase::STOP => {
            state.curl.stop_warning();
            mobs.set_state(mob, &state.encode());
            false
        }
        _ => false,
    }
}

pub(super) fn snake_tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(mobs), Ok(ai), Some(now)) = (mobs::require(), mob_ai::require(), world.game_time())
    else {
        return;
    };
    let mut state = read_state(mobs, mob);
    let before = state.encode();
    let target = ai.target(mob);
    // Warning goals are transient on load; do not retain a vanished predator.
    if let Some(id) = state.curl.target
        && warning_position(world, mob, id).is_none()
    {
        state.curl.stop_warning();
    }
    state.curl.tick(target.is_some());
    if state.curl.rattling {
        rattle_tick(world, mob, &mut state);
    }
    let after = state.encode();
    if before != after {
        mobs.set_state(mob, &after);
    }
    if let Ok(presentation) = mobs::require_presentation() {
        let (pose, variant) = visual_state(RATTLESNAKE, state, now);
        presentation.set(world, mob, pose, variant);
    }
}

pub(super) fn snake_travel(mob: Entity<'_>) -> Option<[f64; 3]> {
    let mobs = mobs::require().ok()?;
    if !mob.view()?.on_ground || read_state(mobs, mob).curl.mode == 0 {
        return None;
    }
    let ai = mob_ai::require().ok()?;
    if ai.navigating(mob) {
        ai.stop(mob);
    }
    Some([0.; 3])
}

fn target_goal(
    phase: u32,
    key: u64,
    world: World<'_>,
    mob: Entity<'_>,
    kind: &str,
    mobs: mobs::Mobs,
    ai: mob_ai::MobAi,
) -> bool {
    if phase == goal_phase::TICK {
        return false;
    }
    let mut state = read_state(mobs, mob);
    if phase == goal_phase::CAN_START {
        let (candidate, hit) = if key == RETALIATION_TARGET {
            let direct = ai
                .last_hurt_by(mob)
                .filter(|(_, hit)| {
                    state.fresh_hit(*hit)
                        && mob.age().is_some_and(|age| age.saturating_sub(*hit) <= 100)
                })
                .and_then(|(id, hit)| {
                    retaliation_candidate(world, mob, kind, id).map(|candidate| (candidate, hit))
                });
            if let Some((candidate, hit)) = direct {
                (Some(candidate), Some(hit))
            } else {
                let alert = (kind == ROADRUNNER)
                    .then(|| alerted_target(world, mob))
                    .flatten()
                    .and_then(|id| retaliation_candidate(world, mob, kind, id));
                (alert, None)
            }
        } else {
            // Java reduces the configured interval for alternate selector ticks.
            let interval = match key {
                PREY_TARGET if kind == ROADRUNNER => 28,
                PREY_TARGET | JERBOA_TARGET => 8,
                PLAYER_TARGET => 2,
                _ => return false,
            };
            if random(interval) != 0 {
                return false;
            }
            let search = TargetSearch {
                prey: key == PREY_TARGET,
                jerboa: key == JERBOA_TARGET,
                player: key == PLAYER_TARGET,
            };
            (choose_target(world, mob, kind, search), None)
        };
        let Some((target, _)) = candidate else {
            return false;
        };
        state.pending_target = Some(target);
        state.pending_hit = hit;
        mobs.set_state(mob, &state.encode());
        return true;
    }
    if phase == goal_phase::START {
        let target = state.pending_target.take();
        let hit = state.pending_hit.take();
        state.clear_active_target();
        if target.is_some() && ai.set_target(world, mob, target) {
            state.short_target = key == PLAYER_TARGET;
            state.retaliating = key == RETALIATION_TARGET;
            if kind == RATTLESNAKE && state.short_target {
                state.curl.set_curled(false);
                state.curl.set_rattling(true);
            }
            if let Some(hit) = hit {
                state.last_hit = hit;
                if kind == ROADRUNNER
                    && let Some(target) = target
                {
                    alert_others(world, mob, target);
                }
            }
            if kind == ROADRUNNER && state.retaliating {
                mob.set_data(ALERT, &[]);
            }
        }
        mobs.set_state(mob, &state.encode());
        return false;
    }
    if phase == goal_phase::STOP {
        ai.set_target(world, mob, None);
        state.clear_active_target();
        mobs.set_state(mob, &state.encode());
        return false;
    }
    if phase != goal_phase::CONTINUE {
        return false;
    }
    let (Ok(entities), Some(id), Some(view)) = (entities::require(), ai.target(mob), mob.view())
    else {
        return false;
    };
    let target = entities
        .with_entity(world, id, |target| {
            if target.is_attackable() != Some(true)
                || matches!(mobs.game_mode(target), Some(1 | 3))
                || mobs.allied(mob, target)
            {
                return None;
            }
            Some((
                target.view()?.position,
                visible(world, mob, target) == Some(true),
            ))
        })
        .flatten();
    let Some((position, seen)) = target else {
        return false;
    };
    let range = if key == PLAYER_TARGET {
        2.
    } else {
        follow_range(mob, kind)
    };
    if distance_sq(view.position, position) > range * range {
        return false;
    }
    let before = state.unseen;
    let keep = state.remember_visibility(seen);
    if state.unseen != before {
        mobs.set_state(mob, &state.encode());
    }
    keep
}

pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(mobs), Ok(ai), Ok(entities)) =
        (mobs::require(), mob_ai::require(), entities::require())
    else {
        return false;
    };
    let Some(kind) = mobs.kind(mob) else {
        return false;
    };
    if key == PRESENTATION {
        if phase == goal_phase::TICK
            && let (Ok(presentation), Some(now)) = (mobs::require_presentation(), world.game_time())
        {
            let (pose, variant) = visual_state(kind, read_state(mobs, mob), now);
            presentation.set(world, mob, pose, variant);
        }
        return matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE);
    }
    if key == FEATHERS {
        if phase == goal_phase::TICK {
            feather_tick(world, mob, mobs);
        }
        return matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE);
    }
    if key == CURL {
        return curl_goal(phase, world, mob, mobs, ai);
    }
    if key != COMBAT {
        return target_goal(phase, key, world, mob, kind, mobs, ai);
    }
    if phase == goal_phase::STOP {
        ai.stop(mob);
        let mut state = read_state(mobs, mob);
        state.attack_at = 0;
        state.next_attack = 0;
        mobs.set_state(mob, &state.encode());
        return false;
    }
    let (Some(id), Some(view), Some(now)) = (ai.target(mob), mob.view(), world.game_time()) else {
        return false;
    };
    let target = entities
        .with_entity(world, id, |target| {
            if target.is_attackable() != Some(true)
                || matches!(mobs.game_mode(target), Some(1 | 3))
                || mobs.allied(mob, target)
            {
                return None;
            }
            Some((target.view()?.position, mobs.kind(target)))
        })
        .flatten();
    let Some((position, target_kind)) = target else {
        return false;
    };
    if matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE) {
        return true;
    }
    if phase != goal_phase::TICK {
        return false;
    }
    let mut state = read_state(mobs, mob);
    let dist = distance_sq(view.position, position);
    let (reach, delay, cooldown, speed) = if kind == ROADRUNNER {
        (1.3_f64, 3, 20, 1.)
    } else {
        (2., 8, 20, 1.2)
    };
    ai.look_at(mob, position);
    if dist >= reach * reach {
        if !ai.navigating(mob) || now % 10 == 0 {
            ai.walk_to(mob, position, speed);
        }
    } else {
        ai.stop(mob);
        if state.attack_at == 0 && now >= state.next_attack {
            state.attack_at = now + delay;
            state.next_attack = now + cooldown;
            mobs.set_state(mob, &state.encode());
        }
    }
    if kind == RATTLESNAKE && state.attack_at != 0 && now == state.attack_at - 4 {
        mob_sound(world, mob, "alexsmobs:rattlesnake_attack", 1.);
    }
    if state.attack_at != 0 && now >= state.attack_at {
        state.attack_at = 0;
        mobs.set_state(mob, &state.encode());
        if dist < reach * reach {
            let juvenile = kind == RATTLESNAKE && baby(mob);
            let base = if kind == RATTLESNAKE {
                mobs::require_lifecycle()
                    .ok()
                    .and_then(|lifecycle| lifecycle.attribute_base(mob, "minecraft:attack_damage"))
                    .filter(|value| value.is_finite() && *value >= 0.)
                    .map(|value| value as f32)
                    .or_else(|| mob_nbt(mob).as_ref().and_then(attack_base))
                    .unwrap_or(2.)
            } else {
                2.
            };
            let (damage, poison) = bite(kind, target_kind, juvenile, base);
            ai.attack(world, mob, id, damage);
            if let Some(amplifier) = poison {
                entities.with_entity(world, id, |target| {
                    target.add_effect("minecraft:poison", 300, amplifier, false, true)
                });
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn meep_smoke_requires_dry_ground_and_running_speed() {
        assert!(meep_trail(true, true, false, [0.2, 0., 0.]));
        assert!(!meep_trail(true, true, false, [0.1, 0., 0.]));
        assert!(!meep_trail(true, false, false, [1., 0., 0.]));
        assert!(!meep_trail(true, true, true, [1., 0., 0.]));
        assert!(!meep_trail(false, true, false, [1., 0., 0.]));
    }
    #[test]
    fn displaced_target_stop_preserves_replacement_candidate_and_consumed_hit() {
        let mut state = State {
            pending_target: Some(21),
            pending_hit: Some(44),
            last_hit: 42,
            short_target: true,
            retaliating: true,
            unseen: 50,
            attack_at: 100,
            next_attack: 120,
            ..State::default()
        };
        state.clear_active_target();
        assert_eq!(state.pending_target, Some(21));
        assert_eq!(state.pending_hit, Some(44));
        assert!(!state.fresh_hit(42));
        assert!(state.fresh_hit(44));
        assert!(!state.short_target);
        assert!(!state.retaliating);
        assert_eq!(
            (state.unseen, state.attack_at, state.next_attack),
            (0, 0, 0)
        );
    }

    #[test]
    fn presentation_preserves_attack_windows_and_variants() {
        let mut state = State {
            next_attack: 120,
            meep: true,
            ..State::default()
        };
        assert_eq!(visual_state(ROADRUNNER, state, 99), ("", "meep"));
        assert_eq!(visual_state(ROADRUNNER, state, 100), ("bite", "meep"));
        assert_eq!(visual_state(ROADRUNNER, state, 109), ("bite", "meep"));
        assert_eq!(visual_state(ROADRUNNER, state, 110), ("", "meep"));
        state.curl.mode = WARNING;
        assert_eq!(visual_state(RATTLESNAKE, state, 119), ("bite", ""));
        assert_eq!(visual_state(RATTLESNAKE, state, 120), ("rattle", ""));
        state.curl.mode = CURLED;
        assert_eq!(visual_state(RATTLESNAKE, state, 121), ("curl", ""));
        state.curl.mode = 0;
        assert_eq!(visual_state(RATTLESNAKE, state, 122), ("", ""));
    }

    #[test]
    fn desert_combat_matches_release_exceptions() {
        assert_eq!(bite(ROADRUNNER, Some(RATTLESNAKE), false, 9.), (2., None));
        assert_eq!(bite(RATTLESNAKE, Some(ROADRUNNER), true, 9.), (1., None));
        assert_eq!(bite(RATTLESNAKE, None, false, 2.), (2., Some(2)));
        assert_eq!(bite(RATTLESNAKE, None, true, 2.), (4., Some(4)));
        assert_eq!(bite(RATTLESNAKE, None, false, 5.), (5., Some(2)));
        assert_eq!(bite(RATTLESNAKE, None, true, 5.), (10., Some(4)));
    }
    #[test]
    fn target_search_preserves_release_priorities_and_species() {
        let search = TargetSearch {
            prey: true,
            jerboa: true,
            player: true,
        };
        assert_eq!(
            search.priority(
                ROADRUNNER,
                Some(RATTLESNAKE),
                "minecraft:rabbit",
                false,
                10.
            ),
            Some(1)
        );
        assert_eq!(
            search.priority(ROADRUNNER, None, "minecraft:rabbit", false, 1.),
            None
        );
        assert_eq!(
            retaliation_priority(ROADRUNNER, None, "minecraft:zombie", false),
            Some(2)
        );
        assert_eq!(
            search.priority(ROADRUNNER, None, "minecraft:player", true, 1.),
            None
        );
        assert_eq!(
            search.priority(
                RATTLESNAKE,
                Some(RATTLESNAKE),
                "minecraft:rabbit",
                false,
                1.
            ),
            None
        );
        assert_eq!(
            search.priority(RATTLESNAKE, None, "minecraft:rabbit", false, 1.),
            Some(1)
        );
        assert_eq!(
            search.priority(
                RATTLESNAKE,
                Some("alexsmobs:jerboa"),
                "minecraft:rabbit",
                false,
                1.
            ),
            Some(2)
        );
        assert_eq!(
            search.priority(RATTLESNAKE, None, "minecraft:player", true, 4.),
            None
        );
        assert_eq!(
            search.priority(RATTLESNAKE, None, "minecraft:player", true, 3.99),
            Some(4)
        );
        assert_eq!(
            retaliation_priority(RATTLESNAKE, None, "minecraft:player", false),
            Some(3)
        );
        let player_only = TargetSearch {
            player: true,
            ..TargetSearch::default()
        };
        assert_eq!(
            player_only.priority(RATTLESNAKE, None, "minecraft:rabbit", false, 1.),
            None
        );
        assert_eq!(
            player_only.priority(RATTLESNAKE, None, "minecraft:player", true, 1.),
            Some(4)
        );
    }
    #[test]
    fn bite_uses_saved_base_attribute_and_baby_age() {
        use fastnbt::Value;
        let attribute = Value::Compound(MobNbt::from([
            ("id".into(), Value::String("minecraft:attack_damage".into())),
            ("base".into(), Value::Double(5.)),
            (
                "modifiers".into(),
                Value::List(vec![Value::Compound(MobNbt::from([
                    ("amount".into(), Value::Double(10.)),
                    ("operation".into(), Value::String("add_value".into())),
                ]))]),
            ),
        ]));
        let nbt = MobNbt::from([
            ("Age".into(), Value::Int(-200)),
            ("attributes".into(), Value::List(vec![attribute])),
        ]);
        assert!(is_baby(&nbt));
        assert_eq!(attack_base(&nbt), Some(5.));
        assert_eq!(
            bite(RATTLESNAKE, None, is_baby(&nbt), attack_base(&nbt).unwrap()),
            (10., Some(4))
        );
        assert_eq!(attack_base(&MobNbt::new()), None);
    }
    #[test]
    fn state_and_feather_range() {
        let state = State {
            feathers: 47999,
            attack_at: 123,
            next_attack: 140,
            pending_target: Some(91),
            passive_sample_at: 200,
            juvenile_ticks: 25,
            meep: true,
            curl: CurlState {
                mode: WARNING,
                elapsed: 0,
                target: Some(7),
                duration: 75,
                rattling: true,
            },
            rattle_ticks: 23,
            short_target: true,
            last_hit: 42,
            pending_hit: Some(43),
            retaliating: true,
            unseen: 50,
        };
        assert_eq!(State::decode(&state.encode()).encode(), state.encode());
        let mut old = state.encode();
        old[38..46].copy_from_slice(&400_i64.to_le_bytes());
        let migrated = State::decode(&old[..67]);
        assert_eq!(migrated.curl.elapsed, 0);
        assert!(migrated.curl.rattling);
        assert_eq!(migrated.curl.mode, WARNING);
        let legacy = State::decode(&state.encode()[..20]);
        assert_eq!(legacy.feathers, 47999);
        assert_eq!(legacy.attack_at, 123);
        assert_eq!(legacy.next_attack, 140);
        assert_eq!(legacy.pending_target, None);
        let prior = State::decode(&state.encode()[..24]);
        assert_eq!(prior.pending_target, Some(91));
        assert_eq!(prior.juvenile_ticks, 0);
        assert!(!prior.meep);
        let prior = State::decode(&state.encode()[..37]);
        assert!(prior.meep);
        assert_eq!(prior.curl.mode, 0);
        let prior = State::decode(&state.encode()[..54]);
        assert_eq!(prior.rattle_ticks, 0);
        assert!(!prior.short_target);
        let prior = State::decode(&state.encode()[..56]);
        assert_eq!(prior.last_hit, 0);
        assert_eq!(prior.pending_hit, None);
        assert!(!prior.retaliating);
        assert_eq!(prior.unseen, 0);
        assert_eq!(State::decode(&[1, 2]).encode(), State::default().encode());
        for _ in 0..1000 {
            assert!((24000..48000).contains(&feather_interval()));
        }
        assert!(roadrunner_immune("minecraft:cactus"));
        assert!(roadrunner_immune("minecraft:falling_anvil"));
        assert!(roadrunner_immune("minecraft:fall"));
        assert!(!roadrunner_immune("minecraft:mob_attack"));
    }

    #[test]
    fn roadrunner_flutters_only_while_falling() {
        assert_eq!(
            roadrunner_fall_motion(false, [3., -2.5, -4.]),
            Some([3., -2., -4.])
        );
        assert_eq!(roadrunner_fall_motion(true, [3., -2.5, -4.]), None);
        assert_eq!(roadrunner_fall_motion(false, [3., 1., -4.]), None);
        assert_eq!(roadrunner_fall_motion(false, [3., 0., -4.]), None);
    }

    #[test]
    fn retaliation_consumes_only_started_hits_and_remembers_obscured_targets() {
        let mut state = State {
            retaliating: true,
            pending_hit: Some(42),
            ..State::default()
        };
        assert!(state.fresh_hit(42));
        state.last_hit = state.pending_hit.take().unwrap();
        assert!(!state.fresh_hit(42));
        assert!(state.fresh_hit(43));
        for _ in 0..150 {
            assert!(state.remember_visibility(false));
        }
        assert!(!state.remember_visibility(false));
        assert!(state.remember_visibility(true));
        assert_eq!(state.unseen, 0);
        state.retaliating = false;
        for _ in 0..30 {
            assert!(state.remember_visibility(false));
        }
        assert!(!state.remember_visibility(false));
        assert_eq!(
            retaliation_priority(ROADRUNNER, Some(RATTLESNAKE), "minecraft:rabbit", false),
            None
        );
        assert_eq!(
            retaliation_priority(ROADRUNNER, None, "minecraft:player", false),
            None
        );
        assert_eq!(
            retaliation_priority(RATTLESNAKE, None, "minecraft:player", false),
            Some(3)
        );
    }

    #[test]
    fn universal_anger_blocks_player_retaliation_only() {
        assert_eq!(
            retaliation_priority(RATTLESNAKE, None, "minecraft:player", true),
            None
        );
        assert_eq!(
            retaliation_priority(RATTLESNAKE, None, "minecraft:player", false),
            Some(3)
        );
        assert_eq!(
            retaliation_priority(RATTLESNAKE, None, "minecraft:zombie", true),
            Some(3)
        );
        assert_eq!(
            retaliation_priority(ROADRUNNER, None, "minecraft:zombie", true),
            Some(2)
        );
        assert_eq!(
            retaliation_priority(ROADRUNNER, None, "minecraft:player", false),
            None
        );
    }

    #[test]
    fn juvenile_feather_timer_pauses_and_resumes() {
        let mut state = State {
            feathers: 2,
            juvenile_ticks: 3,
            ..State::default()
        };
        for _ in 0..3 {
            assert!(!feather_due(&mut state));
            assert_eq!(state.feathers, 2);
        }
        assert!(!feather_due(&mut state));
        assert_eq!(state.feathers, 1);
        assert!(feather_due(&mut state));
    }

    #[test]
    fn rattle_counter_repeats_after_fifty_one_active_ticks() {
        let mut counter = 0;
        assert!(rattle_due(&mut counter));
        for _ in 0..50 {
            assert!(!rattle_due(&mut counter));
        }
        assert!(rattle_due(&mut counter));
    }

    #[test]
    fn meep_name_matches_literal_and_styled_components() {
        use fastnbt::Value;
        let named = |name| MobNbt::from([("CustomName".into(), name)]);
        assert!(meep_name(&named(Value::String("§aMEEP".into()))));
        assert!(meep_name(&named(Value::Compound(MobNbt::from([
            ("text".into(), Value::String("Me".into())),
            (
                "extra".into(),
                Value::List(vec![Value::String("ep!".into())])
            ),
        ])))));
        assert!(!meep_name(&named(Value::String("Roadrunner".into()))));
        assert!(!meep_name(&MobNbt::new()));
        assert!(meep_text("§aMEEP"));
        assert!(meep_text("Meep!"));
        assert!(!meep_text("Roadrunner"));
    }

    #[test]
    fn rattlesnake_warning_keeps_curl_until_threat_leaves() {
        let mut curl = CurlState {
            target: Some(7),
            ..CurlState::default()
        };
        curl.warn();
        assert_eq!(curl.mode, WARNING);
        for _ in 0..100 {
            curl.tick(false);
        }
        assert_eq!(curl.elapsed, 0);
        curl.stop_warning();
        assert_eq!(curl.mode, CURLED);
        assert_eq!(curl.target, None);
        for _ in 0..75 {
            curl.tick(false);
        }
        assert_eq!(curl.mode, CURLED);
        assert_eq!(curl.elapsed, 75);
        curl.tick(true);
        assert_eq!(curl.mode, 0);
        assert_eq!(curl.elapsed, 0);
        assert!((75..125).contains(&curl.duration));
        curl.set_rattling(true);
        curl.tick(true);
        assert_eq!(curl.mode, 0);
        assert!(curl.rattling);
        curl.tick(false);
        assert_eq!(curl.mode, WARNING);
        assert!(warnable(Some(ROADRUNNER), None));
        assert!(warnable(None, Some(0)));
        assert!(warnable(None, Some(2)));
        assert!(!warnable(None, Some(1)));
        assert!(!warnable(None, Some(3)));
        assert!(!warnable(Some(RATTLESNAKE), None));
    }

    #[test]
    fn desert_spawn_floor_uses_the_released_species_tags() {
        assert_eq!(
            spawn_floor_tag(ROADRUNNER),
            Some("alexsmobs:roadrunner_spawns")
        );
        assert_eq!(
            spawn_floor_tag(RATTLESNAKE),
            Some("alexsmobs:rattlesnake_spawns")
        );
        assert_eq!(spawn_floor_tag("alexsmobs:gazelle"), None);
    }

    #[test]
    fn desert_breeding_uses_species_food_and_requires_edible_meat() {
        let tagged = |tag: &str, item: &str| {
            matches!(
                (tag, item),
                ("alexsmobs:roadrunner_breedables", "alexsmobs:maggot")
                    | ("minecraft:meat", "example:jerky")
            )
        };
        assert!(breeding_food(ROADRUNNER, "alexsmobs:maggot", true, tagged));
        assert!(!breeding_food(
            ROADRUNNER,
            "minecraft:wheat_seeds",
            false,
            tagged
        ));
        assert!(breeding_food(RATTLESNAKE, "minecraft:beef", true, tagged));
        assert!(breeding_food(RATTLESNAKE, "example:jerky", true, tagged));
        assert!(!breeding_food(RATTLESNAKE, "example:jerky", false, tagged));
        assert!(!breeding_food(RATTLESNAKE, "minecraft:beef", false, tagged));
        assert!(!breeding_food(
            RATTLESNAKE,
            "minecraft:carrot",
            true,
            tagged
        ));
    }
}
