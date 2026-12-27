//! Release 2.0.2 Caramel Cube growth profiles and bounded server cohort split.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, abi,
    content::{Content, World, WorldExtension},
    effects,
    entities::{self, EntitiesExtension, Entity},
    equipment::SpawnRandom,
    mob_ai::{self, Goal, MobAiExtension, NearestTarget, StatefulGoal, goal_control},
    mobs::{self, MobsExtension},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub(crate) enum Size {
    Small = 0,
    Medium = 1,
    Large = 2,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Profile {
    pub(crate) dimensions: [f32; 3],
    pub(crate) health: f32,
    pub(crate) speed: f64,
    pub(crate) damage: f64,
    pub(crate) jump_bonus: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Offspring {
    pub(crate) size: Size,
    pub(crate) position: [f64; 3],
    pub(crate) yaw: f32,
}

const MARKER: u8 = 1;

impl Size {
    pub(crate) fn from_roll(roll: u32) -> Option<Self> {
        match roll {
            0 => Some(Self::Small),
            1 => Some(Self::Medium),
            2 => Some(Self::Large),
            _ => None,
        }
    }

    pub(crate) fn load(bytes: &[u8]) -> Option<Self> {
        match bytes {
            [MARKER, size] => Self::from_roll(u32::from(*size)),
            _ => None,
        }
    }

    pub(crate) const fn bytes(self) -> [u8; 2] {
        [MARKER, self as u8]
    }

    pub(crate) fn profile(self) -> Profile {
        let width = match self {
            Self::Small => 0.8,
            Self::Medium => 1.5,
            Self::Large => 3.5,
        };
        let ordinal = self as u8;
        Profile {
            dimensions: [width, width, width * 0.5],
            health: 4.0 + 6.0 * f32::from(ordinal),
            // Float addition takes place before widening in the release.
            speed: f64::from(0.25_f32 + 0.1_f32 * f32::from(ordinal)),
            damage: 2.0 + 2.0 * f64::from(ordinal),
            jump_bonus: [0.0, 0.1, 0.3][usize::from(ordinal)],
        }
    }

    pub(crate) fn drops_loot(self) -> bool {
        self == Self::Small
    }

    // The release's large parent never draws a random child count. Medium
    // draws nextInt(2) once; small does not split or consume a yaw draw.
    pub(crate) fn offspring(
        self,
        center: [f64; 3],
        mut count_roll: impl FnMut() -> Option<u32>,
        mut yaw_roll: impl FnMut() -> Option<f32>,
    ) -> Option<Vec<Offspring>> {
        if !center.into_iter().all(f64::is_finite) {
            return None;
        }
        let (size, count) = match self {
            Self::Small => return Some(Vec::new()),
            Self::Medium => {
                let roll = count_roll()?;
                if roll >= 2 {
                    return None;
                }
                (Self::Small, 2 + roll)
            }
            Self::Large => (Self::Medium, 2),
        };
        let radius = f64::from(self as u8) / 4.0;
        (0..count)
            .map(|i| {
                let yaw = yaw_roll()?;
                if !(0.0..1.0).contains(&yaw) {
                    return None;
                }
                Some(Offspring {
                    size,
                    position: [
                        center[0] + (f64::from(i % 2) - 0.5) * radius,
                        center[1] + 0.5,
                        center[2] + (f64::from(i / 2) - 0.5) * radius,
                    ],
                    yaw: yaw * 360.0,
                })
            })
            .collect()
    }

    pub(crate) fn apply(self, mob: Entity<'_>, refill: bool) -> Option<()> {
        let health = mobs::require_health().ok()?;
        let registry = mobs::require().ok()?;
        let profile = self.profile();
        if !mob.set_mob_dimensions(profile.dimensions)
            || !health.set_attribute(mob, "minecraft:max_health", f64::from(profile.health))
            || !health.set_attribute(mob, "minecraft:movement_speed", profile.speed)
            || !health.set_attribute(mob, "minecraft:attack_damage", profile.damage)
            || (refill && !health.set(mob, profile.health))
            || !registry.set_state(mob, &self.bytes())
        {
            return None;
        }
        Some(())
    }
}

impl Offspring {
    /// The scope owner must discard all matching tentative children if any
    /// member of the cohort is refused; this is not an atomic crash settlement.
    pub(crate) fn initialize(self, entity: Entity<'_>) -> Option<()> {
        self.size.apply(entity, true)?;
        entity.change(&abi::EntityChange {
            mask: abi::SET_YAW | abi::SET_BODY_YAW,
            yaw: self.yaw,
            body_yaw: self.yaw,
            ..Default::default()
        });
        Some(())
    }
}

pub(crate) const ID: &str = "alexscaves:caramel_cube";
const DEATH_TICK: u8 = 20;

// The release rejects Hunger after the inherited native effect admission.
// Its explicit override does not veto Poison (2.0.2 uses MobEffects.f_19612_).
pub(crate) fn effect_allowed(effect: &str) -> bool {
    effect != "minecraft:hunger"
}

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::Random)?;
    crate::melted_caramel::require(content)?;
    mobs::require_registered_slime_splits()?;
    effects::require()?.require_effect_veto()?;
    let entities = entities::require()?;
    for ext in [
        EntitiesExtension::Movement,
        EntitiesExtension::MobGeometry,
        EntitiesExtension::Carriers,
        EntitiesExtension::CombatEffects,
        EntitiesExtension::WaterContact,
        EntitiesExtension::DamageAccepted,
        EntitiesExtension::CombatRandom,
    ] {
        entities.require_extension(ext)?;
    }
    let registry = mobs::require()?;
    for ext in [
        MobsExtension::Taming,
        MobsExtension::DeathTicks,
        MobsExtension::SpawnContext,
    ] {
        registry.require_extension(ext)?;
    }
    mobs::require_health()?.require_attributes()?;
    mobs::require_lifecycle()?;
    mobs::require_fall_damage_reduction()?;
    mobs::require_behavior()?;
    mobs::require_loot()?;
    mob_ai::require()?.require_extension(MobAiExtension::Combat)?;
    mob_ai::require()?.require_extension(MobAiExtension::VanillaGoals)?;
    mob_ai::require()?.require_request_jump()?;
    mob_ai::require_stateful_goals()?;
    mob_ai::require_timed_goals()?;
    mob_ai::require_steering()?;
    Ok(())
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let registry = mobs::require().map_err(missing)?;
    mobs::require_fall_damage_reduction()
        .map_err(missing)?
        .configure(reg, ID, 5)?;
    mobs::require_behavior()
        .map_err(missing)?
        .set_experience_reward(reg, ID, 2)?;
    effects::require()
        .map_err(missing)?
        .on_effect(reg, ID, crate::mob_catalog::effect_allowed)?;
    entities::require().map_err(missing)?.on_damage_accepted(
        reg,
        ID,
        crate::mob_catalog::accepted_hurt,
    )?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        ID,
        mobs::carrier_behavior::SLIME,
        Some(crate::mob_catalog::tick),
        None,
    )?;
    mob_ai::require().map_err(missing)?.replace_goals(reg, ID)?;
    registry.on_spawn_context(reg, ID, spawned)?;
    registry.on_death(reg, ID, death)?;
    registry.on_death_tick(reg, ID, death_tick)?;
    let targets = mob_ai::require_timed_goals().map_err(missing)?;
    for (priority, target) in [(1, "minecraft:player"), (3, "minecraft:husk")] {
        targets.add_target(
            reg,
            ID,
            priority,
            NearestTarget {
                target,
                check_interval: 10,
                check_visibility: true,
                check_can_navigate: false,
            },
        )?;
    }
    let stateful = mob_ai::require_stateful_goals().map_err(missing)?;
    stateful.add::<Floating>(
        reg,
        &Goal {
            kind: ID,
            key: 0xc246_38ae_b350_fa71,
            priority: 1,
            controls: goal_control::MOVE | goal_control::JUMP,
        },
    )?;
    stateful.add::<Grounded>(
        reg,
        &Goal {
            kind: ID,
            key: 0xdc11_c186_1352_d450,
            priority: 2,
            controls: goal_control::MOVE | goal_control::LOOK,
        },
    )
}

fn size_of(mob: Entity<'_>) -> Option<Size> {
    let state = mobs::require().ok()?.state(mob)?;
    Size::load(&state)
}

pub(crate) fn accepted_hurt(world: World<'_>, mob: Entity<'_>) {
    if let Some(size) = size_of(mob) {
        crate::melted_caramel::splash_accepted(world, mob, size);
    }
}

fn spawned(_: World<'_>, mob: Entity<'_>, reason: u32, mut random: SpawnRandom<'_>) {
    // The parent's split owns explicit child size. Spawn/reload must never draw it again.
    if !matches!(
        reason,
        abi::vanilla_spawn_reason::MOB_SUMMONED
            | abi::vanilla_spawn_reason::LOAD
            | abi::vanilla_spawn_reason::DIMENSION_TRAVEL
    ) && let Some(size) = random.below(3).and_then(Size::from_roll)
    {
        size.apply(mob, true);
    }
}

fn geometry_matches(size: Size, measured_width: f64, scale: f64) -> bool {
    measured_width.is_finite()
        && scale.is_finite()
        && scale > 0.0
        && (measured_width - f64::from(size.profile().dimensions[0]) * scale).abs() <= 1e-4
}

pub(crate) fn tick(_: World<'_>, mob: Entity<'_>) {
    let Ok(registry) = mobs::require() else {
        return;
    };
    let Some(bytes) = registry.state(mob) else {
        return;
    };
    if bytes.is_empty() {
        // Existing pre-port saves have no release size marker. Do not roll on load.
        Size::Small.apply(mob, false);
        return;
    }
    if let Some(size) = Size::load(&bytes)
        && let Some(shape) = mob.body()
        && let Some(scale) = mob.attribute_value("minecraft:scale")
        && !geometry_matches(size, shape.max[0] - shape.min[0], scale)
    {
        // Host collision override is live; rehydrate it if normal disk restore
        // rebuilt the carrier body, never refill saved health.
        size.apply(mob, false);
    }
}

fn death(_: World<'_>, mob: Entity<'_>) {
    if size_of(mob).is_some_and(|s| !s.drops_loot())
        && let Ok(loot) = mobs::require_loot()
    {
        loot.suppress(mob);
    }
}

struct ChildIdentity {
    id: i32,
    uuid: [u8; 16],
}

fn rollback_children(
    world: World<'_>,
    entities: entities::Entities,
    registry: mobs::Mobs,
    seen: &[ChildIdentity],
) {
    for child in seen {
        entities.with_entity(world, child.id, |entity| {
            if registry.kind(entity) == Some(ID) && registry.uuid(entity) == Some(child.uuid) {
                entity.discard();
            }
        });
    }
}

fn death_tick(world: World<'_>, mob: Entity<'_>, age: u8) {
    if age != DEATH_TICK {
        return;
    }
    let (Some(size), Some(view), Ok(registry), Ok(entities), Ok(split)) = (
        size_of(mob),
        mob.view(),
        mobs::require(),
        entities::require(),
        mobs::require_registered_slime_splits(),
    ) else {
        return;
    };
    let Some(children) = size.offspring(
        view.position,
        || world.random_int(2).and_then(|n| n.try_into().ok()),
        || world.random_float(),
    ) else {
        return;
    };
    let mut seen = Vec::with_capacity(children.len());
    for child in children {
        let Some(id) = split.spawn_child(mob, child.position, |entity| {
            child.initialize(entity).is_some()
                && size_of(entity) == Some(child.size)
                && registry
                    .health(entity)
                    .is_some_and(|(hp, max)| hp == child.size.profile().health && hp == max)
        }) else {
            rollback_children(world, entities, registry, &seen);
            return;
        };
        let registered = entities
            .with_entity(world, id, |entity| {
                if registry.kind(entity) != Some(ID) {
                    return None;
                }
                Some(ChildIdentity {
                    id,
                    uuid: registry.uuid(entity)?,
                })
            })
            .flatten();
        let Some(identity) = registered else {
            rollback_children(world, entities, registry, &seen);
            // Missing/foreign IDs aren't safe to discard. No crash or broader
            // spawn atomicity claim follows from the ordinary refusal path.
            return;
        };
        seen.push(identity);
    }
}
fn floating(mob: Entity<'_>) -> Option<bool> {
    let (water, _, lava) = mob.water_contact()?;
    Some(water || lava)
}

#[derive(Default)]
struct Floating;

impl StatefulGoal for Floating {
    fn can_start(&mut self, _: World<'_>, mob: Entity<'_>) -> bool {
        size_of(mob).is_some() && floating(mob) == Some(true)
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        self.can_start(world, mob)
    }

    fn tick(&mut self, _: World<'_>, mob: Entity<'_>) {
        // The release asks native JumpControl for a pulse rather than writing
        // velocity in water or lava. Reserve MOVE/JUMP as its FloatGoal does.
        if mob.combat_random_float().is_some_and(|roll| roll < 0.8)
            && let Ok(ai) = mob_ai::require()
        {
            ai.request_jump(mob);
        }
        if let (Ok(steering), Some(speed)) = (
            mob_ai::require_steering(),
            mob.attribute_value("minecraft:movement_speed"),
        ) {
            steering.set_speed(mob, (speed * 1.2) as f32);
        }
    }
}

// Java's MoveHelper tests jumpDelay-- <= 0; a positive countdown is consumed
// only on a grounded tick, and a hop is admitted on the following zero tick.
fn ground_delay_ready(delay: &mut u16) -> bool {
    if *delay == 0 {
        true
    } else {
        *delay -= 1;
        false
    }
}

#[derive(Default)]
struct Grounded {
    jump_delay: u16,
    attack_cooldown: u8,
    has_jumped: bool,
    grounded_after_jump: u8,
    turn_delay: u16,
    wander_yaw: f32,
}

impl StatefulGoal for Grounded {
    fn can_start(&mut self, _: World<'_>, mob: Entity<'_>) -> bool {
        crate::mob_catalog::logical_entity_id(mob) == ID
            && size_of(mob).is_some()
            && floating(mob) == Some(false)
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        self.can_start(world, mob)
    }

    fn stop(&mut self, _: World<'_>, mob: Entity<'_>) {
        if let Ok(steering) = mob_ai::require_steering() {
            steering.set_speed(mob, 0.0);
        }
        *self = Self::default();
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some(view), Some(size), Some(body), Ok(entities), Ok(ai), Ok(steering)) = (
            mob.view(),
            size_of(mob),
            mob.body(),
            entities::require(),
            mob_ai::require(),
            mob_ai::require_steering(),
        ) else {
            return;
        };
        // Never apply dry attack/hop cadence to a cube already in water or lava.
        if floating(mob) != Some(false) {
            return;
        }
        let target = ai.target(mob).and_then(|id| {
            entities
                .with_entity(world, id, |other| {
                    if other.flags() & abi::ENTITY_ALIVE == 0 {
                        return None;
                    }
                    let pos = other.view()?.position;
                    let shape = other.body()?;
                    Some((id, pos, shape.max[0] - shape.min[0]))
                })
                .flatten()
        });
        if let Some((id, pos, width)) = target {
            let delta: [f64; 3] = std::array::from_fn(|i| pos[i] - view.position[i]);
            let reach = body.max[0] - body.min[0] + 0.25 + width;
            if view.on_ground
                && self.has_jumped
                && self.attack_cooldown == 0
                && delta.into_iter().map(|d| d * d).sum::<f64>() < reach * reach
                && let Some(attack) = mob.attribute_value("minecraft:attack_damage")
            {
                self.attack_cooldown = 5;
                ai.attack(world, mob, id, attack as f32);
            }
            self.wander_yaw = -delta[0].atan2(delta[2]).to_degrees() as f32;
        } else {
            if self.turn_delay == 0
                && let (Some(delay), Some(yaw)) =
                    (mob.combat_random_int(60), mob.combat_random_int(360))
            {
                self.turn_delay = 40 + delay as u16;
                self.wander_yaw = yaw as f32;
            }
            self.turn_delay = self.turn_delay.saturating_sub(1);
        }
        self.attack_cooldown = self.attack_cooldown.saturating_sub(1);
        // Java raises landing squish by one per grounded tick and clears
        // hasJumped at squish 5; never leave contact attacks latched at rest.
        if view.on_ground && self.has_jumped {
            self.grounded_after_jump += 1;
            if self.grounded_after_jump == 5 {
                self.has_jumped = false;
                self.grounded_after_jump = 0;
            }
        }
        let yaw = crate::mob_catalog::turn(view.yaw, self.wander_yaw, 90.0);
        mob.change(&abi::EntityChange {
            mask: abi::SET_YAW | abi::SET_BODY_YAW,
            yaw,
            body_yaw: yaw,
            ..Default::default()
        });
        let speed = mob
            .attribute_value("minecraft:movement_speed")
            .unwrap_or(size.profile().speed);
        if !view.on_ground {
            steering.set_speed(mob, speed as f32);
            return;
        }
        if !ground_delay_ready(&mut self.jump_delay) {
            steering.set_speed(mob, 0.0);
            return;
        }
        self.jump_delay = if target.is_some() { 6 } else { 20 };
        self.has_jumped = true;
        self.grounded_after_jump = 0;
        let jump = mob
            .attribute_value("minecraft:jump_strength")
            .unwrap_or(f64::from(0.42_f32))
            + f64::from(size.profile().jump_bonus);
        mob.change(&abi::EntityChange {
            mask: abi::SET_MOTION,
            motion: [view.motion[0], jump, view.motion[2]],
            ..Default::default()
        });
        steering.set_speed(mob, speed as f32 * if target.is_some() { 1.5 } else { 1.0 });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grounded_hop_delay_uses_the_released_postdecrement() {
        for initial in [6, 20] {
            let mut remaining = initial;
            for _ in 0..initial {
                assert!(!ground_delay_ready(&mut remaining));
            }
            assert_eq!(remaining, 0);
            assert!(ground_delay_ready(&mut remaining));
        }
    }

    #[test]
    fn only_the_released_hunger_effect_is_added_to_native_rejections() {
        assert!(!effect_allowed("minecraft:hunger"));
        for other in [
            "minecraft:poison",
            "minecraft:regeneration",
            "minecraft:weakness",
        ] {
            assert!(effect_allowed(other));
        }
    }

    #[test]
    fn saves_exact_sizes_and_profiles_without_healing_loaded_children() {
        for (ordinal, stats) in [
            (0, (0.8, 4.0, 2.0, 0.0)),
            (1, (1.5, 10.0, 4.0, 0.1)),
            (2, (3.5, 16.0, 6.0, 0.3)),
        ] {
            let size = Size::from_roll(ordinal).unwrap();
            assert_eq!(Size::load(&size.bytes()), Some(size));
            let p = size.profile();
            assert_eq!((p.dimensions[0], p.health, p.damage, p.jump_bonus), stats);
            assert_eq!(p.dimensions[2], stats.0 * 0.5);
            assert_eq!(size.drops_loot(), ordinal == 0);
        }
        assert_eq!(Size::load(&[2, 0]), None);
        assert_eq!(Size::load(&[1, 3]), None);
    }

    #[test]
    fn scaled_collision_does_not_look_like_a_lost_profile_after_restart() {
        assert!(geometry_matches(Size::Large, 1.75, 0.5));
        assert!(geometry_matches(Size::Medium, 3.0, 2.0));
        assert!(!geometry_matches(Size::Medium, 3.0, 1.0));
        assert!(!geometry_matches(Size::Medium, f64::NAN, 1.0));
    }

    #[test]
    fn split_counts_offsets_and_rng_use_follow_parent_size() {
        let center = [10.0, 20.0, 30.0];
        let large = Size::Large
            .offspring(
                center,
                || panic!("large count does not draw"),
                || Some(0.25),
            )
            .unwrap();
        assert_eq!(
            large,
            [
                Offspring {
                    size: Size::Medium,
                    position: [9.75, 20.5, 29.75],
                    yaw: 90.0
                },
                Offspring {
                    size: Size::Medium,
                    position: [10.25, 20.5, 29.75],
                    yaw: 90.0
                },
            ]
        );
        let medium = Size::Medium
            .offspring(center, || Some(1), || Some(0.5))
            .unwrap();
        assert_eq!(medium.len(), 3);
        assert_eq!(
            medium[2],
            Offspring {
                size: Size::Small,
                position: [9.875, 20.5, 30.125],
                yaw: 180.0
            }
        );
        assert!(
            Size::Small
                .offspring(center, || panic!("no count"), || panic!("no yaw"))
                .unwrap()
                .is_empty()
        );
        assert!(
            Size::Medium
                .offspring(center, || Some(2), || Some(0.0))
                .is_none()
        );
    }
}
