//! The Alex's Caves 2.0.2 Mine Guardian and its independently saved anchor.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, abi,
    content::{Content, World, WorldExtension},
    effects::ExplosionSound,
    entities::{self, ENTITY_ALIVE, EntitiesExtension, Entity},
    mob_ai,
    mobs::{self, MobsExtension},
    native_entity::{Event, Phase},
    projectile_world,
};

pub(crate) const ID: &str = "alexscaves:mine_guardian";
pub(crate) const ANCHOR: &str = "alexscaves:mine_guardian_anchor";
const ANCHOR_MARKER: &[u8; 4] = b"mga\x01";
const NO_OWNER: [u8; 16] = [0; 16];
const ANCHOR_DRAG: f64 = 0.9_f32 as f64;
const BURST_TICKS: u8 = 20;

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::Random)?;
    content.require_extension(WorldExtension::ClipColliders)?;
    entities::require()?.require_extension(EntitiesExtension::Movement)?;
    entities::require()?.require_extension(EntitiesExtension::WaterContact)?;
    entities::require()?.require_extension(EntitiesExtension::Data)?;
    entities::require()?.require_extension(EntitiesExtension::CombatRandom)?;
    mobs::require()?.require_extension(MobsExtension::DeathSource)?;
    moddedmc_api::saved_data::require_checked()?;
    mob_ai::require_goal_control()?;
    mob_ai::require_goals()?;
    mob_ai::require_stateful_goals()?;
    mob_ai::require()?.require_extension(mob_ai::MobAiExtension::Combat)?;
    mob_ai::require_steering()?;
    mobs::require_behavior()?;
    let effects = moddedmc_api::effects::require()?;
    effects.require_entity_sound()?;
    effects.require_fluid_transparent_mob_explosion()?;
    mobs::require_lookup()?;
    projectile_world::require_named()?;
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(registry, ID)?;
    ai.configure_navigator(registry, ID, abi::MobNavigator::Swimming)?;
    mobs::require_behavior()
        .map_err(missing)?
        .configure_move_control(registry, ID, crate::mob_catalog::move_control)?;
    let native = mob_ai::require_goals().map_err(missing)?;
    native.add(registry, ID, 2, mob_ai::NativeGoal::LookAround)?;
    native.add(
        registry,
        ID,
        1,
        mob_ai::NativeGoal::Revenge {
            alert_others: false,
        },
    )?;
    let goals = mob_ai::require_stateful_goals().map_err(missing)?;
    goals.add::<Fuse>(
        registry,
        &mob_ai::Goal {
            kind: ID,
            key: 0x6d69_6e65_2d66_7573,
            priority: 0,
            // No movement selector lock: the release wind-up is independent
            // of whether its target remains reachable after ignition.
            controls: 0,
        },
    )?;
    goals.add::<Chase>(
        registry,
        &mob_ai::Goal {
            kind: ID,
            key: 0x6d69_6e65_2d6d_656c,
            priority: 1,
            controls: abi::goal_control::MOVE
                | abi::goal_control::LOOK
                | abi::goal_control::REDUCED_TICK,
        },
    )?;
    let lifecycle = mobs::require_lifecycle().map_err(missing)?;
    lifecycle.configure(registry, ID, 0, Some(crate::mob_catalog::tick), None)?;
    mobs::require()
        .map_err(missing)?
        .on_death(registry, ID, death)
}

fn death(world: World<'_>, guardian: Entity<'_>) {
    let (Ok(mobs), Ok(entities)) = (mobs::require(), entities::require()) else {
        return;
    };
    // MineGuardianEntity.die uses DamageSource.getEntity, not the recent
    // attacker. Ordinary hits and the Guardian's self-discard never pay.
    let Some(killer) = mobs
        .death_source(guardian)
        .and_then(|source| source.causing)
    else {
        return;
    };
    if let Some(Some(uuid)) = entities.with_entity(world, killer, |player| {
        player.as_player().and_then(|_| mobs.uuid(player))
    }) {
        crate::deep_one_reputation::recover_from_guardian(world, guardian, uuid);
    }
}

#[derive(Clone, Copy)]
struct Bond {
    anchor: [u8; 16],
    chain: u8,
}

impl Bond {
    fn read(mob: Entity<'_>) -> Option<Self> {
        let data = mobs::require().ok()?.state(mob)?;
        let &[1, chain, ref uuid @ ..] = data.as_slice() else {
            return None;
        };
        let anchor = <[u8; 16]>::try_from(uuid).ok()?;
        ((7..=12).contains(&chain) && anchor != NO_OWNER).then_some(Self { chain, anchor })
    }

    fn store(self, mob: Entity<'_>) -> bool {
        let Ok(mobs) = mobs::require() else {
            return false;
        };
        let mut data = [0; 18];
        data[..2].copy_from_slice(&[1, self.chain]);
        data[2..].copy_from_slice(&self.anchor);
        mobs.set_state(mob, &data)
    }
}

pub(crate) fn anchor_payload(guardian: Option<[u8; 16]>) -> Vec<u8> {
    let mut bytes = ANCHOR_MARKER.to_vec();
    bytes.extend_from_slice(&guardian.unwrap_or(NO_OWNER));
    bytes
}

fn anchor_guardian(data: &[u8]) -> Option<[u8; 16]> {
    <[u8; 16]>::try_from(data.strip_prefix(ANCHOR_MARKER)?).ok()
}

fn random_uuid(world: World<'_>) -> Option<[u8; 16]> {
    let mut id = [0; 16];
    for word in id.as_chunks_mut::<4>().0 {
        *word = world.random_int(i32::MAX)?.to_le_bytes();
    }
    id[6] = (id[6] & 0x0f) | 0x40;
    id[8] = (id[8] & 0x3f) | 0x80;
    Some(id)
}

fn attach_anchor(world: World<'_>, mob: Entity<'_>) -> Option<()> {
    let mobs = mobs::require().ok()?;
    let guardian = mobs.uuid(mob)?;
    let prior = Bond::read(mob);
    if prior.is_some_and(|link| {
        mobs.by_uuid(world, &link.anchor).is_some()
            || !matches!(
                mobs::require_lookup().map(|lookup| lookup.lookup(world, link.anchor)),
                Ok(mobs::MobIdentity::Absent)
            )
    }) {
        // A saved anchor may be in the adjacent unloaded chunk. Do not
        // substitute a new actor until the indexed UUID is actually absent.
        return None;
    }
    let mut at = mob.view()?.position;
    at[1] += 0.5;
    let anchor = random_uuid(world)?;
    let chain = u8::try_from(7 + world.random_int(6)?).ok()?;
    let spawner = projectile_world::require_named().ok()?;
    if !spawner.spawn(world, ANCHOR, anchor, at, &anchor_payload(Some(guardian))) {
        return None;
    }
    if !(Bond { anchor, chain }).store(mob) {
        if let (Ok(entities), Some(id)) = (entities::require(), mobs.by_uuid(world, &anchor)) {
            entities.with_entity(world, id, |actor| actor.discard());
        }
        return None;
    }
    Some(())
}

pub(crate) fn tick(world: World<'_>, mob: Entity<'_>) {
    // Binding is only needed once for a fresh guardian, or when a known
    // anchor has actually disappeared. Avoid a global lookup every tick.
    if Bond::read(mob).is_none() || mob.age().is_some_and(|age| age % 20 == 0) {
        let _ = attach_anchor(world, mob);
    }
    update_medium(mob);
    let mut scan = Scan::read(mob);
    if mob.age() == Some(1) {
        // The constructor rolls the very first sleep, not just subsequent
        // scans. Scanning and its timer origin are not restored from NBT.
        scan.idle = 200 + mob.combat_random_int(100).unwrap_or_default();
        scan.scanning = false;
        scan.since_scan = 0;
        scan.span = 0;
    }
    scan.step(world, mob);
    scan.store(mob);
}

fn dry_flop(motion: [f64; 3], [x, z, yaw]: [f32; 3]) -> abi::EntityChange {
    let impulse = |roll| f64::from((roll * 2.0_f32 - 1.0_f32) * 0.6_f32);
    abi::EntityChange {
        mask: abi::SET_MOTION | abi::SET_YAW | abi::SET_ON_GROUND,
        motion: [
            motion[0] + impulse(x),
            motion[1] + f64::from(0.6_f32),
            motion[2] + impulse(z),
        ],
        yaw: yaw * 360.0_f32,
        on_ground: false,
        ..Default::default()
    }
}

fn update_medium(mob: Entity<'_>) {
    let Some((wet, _, _)) = mob.water_contact() else {
        return;
    };
    if wet {
        // The release fills its air on body contact, not merely at eye height.
        mob.set_air_supply(300);
        return;
    }
    let Some(view) = mob.view().filter(|view| view.on_ground) else {
        return;
    };
    let (Some(x), Some(z), Some(yaw)) = (
        mob.combat_random_float(),
        mob.combat_random_float(),
        mob.combat_random_float(),
    ) else {
        return;
    };
    // Run after the ordinary living tick. The host marks the real native
    // motion dirty and clears its on-ground state. The Silent-aware flop
    // sound is a separate capability, not an unconditional substitute cue.
    mob.change(&dry_flop(view.motion, [x, z, yaw]));
}

#[derive(Clone, Copy, serde::Deserialize, serde::Serialize)]
#[serde(default)]
struct Scan {
    closed: bool,
    scanning: bool,
    since_target: i32,
    since_scan: i32,
    idle: i32,
    elapsed: i32,
    span: i32,
}

impl Default for Scan {
    fn default() -> Self {
        Self {
            closed: true,
            scanning: false,
            since_target: 10,
            since_scan: 0,
            idle: 200,
            elapsed: 0,
            span: 0,
        }
    }
}

impl Scan {
    const KEY: &str = "alexscaves:mine_guardian_scan";

    fn read(mob: Entity<'_>) -> Self {
        mob.data(Self::KEY)
            .and_then(|bytes| fastnbt::from_bytes(&bytes).ok())
            .unwrap_or_default()
    }

    fn store(self, mob: Entity<'_>) {
        if let Ok(bytes) = fastnbt::to_bytes(&self) {
            mob.set_data(Self::KEY, &bytes);
        }
    }

    fn step(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Ok(ai), Ok(entities)) = (mob_ai::require(), entities::require()) else {
            return;
        };
        let target = ai.target(mob).and_then(|id| {
            entities.with_entity(world, id, |entity| entity.flags() & ENTITY_ALIVE != 0)
        }) == Some(true);
        let wet = mob.water_contact().is_some_and(|flags| flags.0);
        self.since_target = if target {
            0
        } else {
            self.since_target.saturating_add(1)
        };
        self.since_scan = self.since_scan.saturating_add(1);
        if self.scanning {
            self.closed = false;
            if self.elapsed >= self.span {
                self.elapsed = 0;
                self.since_scan = 0;
                self.scanning = false;
                return;
            }
            if self.elapsed % 20 == 0
                && let Ok(effects) = moddedmc_api::effects::require()
            {
                effects.play_entity_sound(
                    world,
                    mob.id(),
                    "alexscaves:mine_guardian_scan",
                    5,
                    1.0,
                    1.0,
                );
            }
            // The ray starts only after the five-tick eye-opening animation.
            if self.elapsed >= 5
                && self.elapsed % 5 == 0
                && let Some(id) = scan_ray(world, mob)
            {
                ai.set_target(world, mob, Some(id));
                self.scanning = false;
            }
            self.elapsed += 1;
        } else if self.closed {
            if target || !wet {
                self.closed = false;
            } else if self.since_target > self.idle && self.since_scan > 200 {
                self.idle = 200 + mob.combat_random_int(100).unwrap_or_default();
                self.scanning = true;
                self.elapsed = 0;
                self.span = 100 + mob.combat_random_int(100).unwrap_or_default();
            }
        } else if wet && self.since_target > 100 {
            self.closed = true;
        }
    }
}

fn scan_ray(world: World<'_>, mob: Entity<'_>) -> Option<i32> {
    let control = mob_ai::require_goal_control().ok()?;
    let entities = entities::require().ok()?;
    let mobs = mobs::require().ok()?;
    let view = mob.view()?;
    let mut eye = view.position;
    eye[1] += mob.eye_height()?;
    let (yaw_sin, yaw_cos) = f64::from(view.head_yaw).to_radians().sin_cos();
    let (pitch_sin, pitch_cos) = f64::from(view.pitch).to_radians().sin_cos();
    let ahead = [-yaw_sin * pitch_cos, -pitch_sin, yaw_cos * pitch_cos];
    let end = std::array::from_fn(|i| eye[i] + ahead[i] * 8.0);
    let span_end = world.clip_colliders(eye, end)?.location.0;
    // The release examines the box centered on the collider-ray endpoint.
    // A player behind the Guardian or simply nearby is not enough.
    let eligible_flags = abi::native_target_predicate::VALID
        | abi::native_target_predicate::CAN_ATTACK
        | abi::native_target_predicate::LINE_OF_SIGHT;
    entities
        .entities_matching(
            world,
            span_end.map(|coordinate| coordinate - 3.5),
            span_end.map(|coordinate| coordinate + 3.5),
            mob.id(),
            0,
        )
        .into_iter()
        .filter_map(|id| {
            let value = entities.with_entity(world, id, |entity| {
                if entity.flags() & abi::ENTITY_IS_PLAYER == 0
                    || mobs.allied(mob, entity)
                    || mobs.allied(entity, mob)
                    || control.target_predicates(mob, id) & eligible_flags != eligible_flags
                {
                    return None;
                }
                Some(magnitude(subtract(entity.view()?.position, view.position)))
            })??;
            Some((id, value))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|result| result.0)
}

#[derive(Default)]
struct Chase {
    timer: u16,
}

fn current_target(world: World<'_>, mob: Entity<'_>) -> Option<([f64; 3], [f64; 3])> {
    let id = mob_ai::require().ok()?.target(mob)?;
    entities::require().ok()?.with_entity(world, id, |target| {
        if target.flags() & ENTITY_ALIVE == 0 {
            return None;
        }
        let at = target.view()?.position;
        let mut eye = at;
        eye[1] += target.eye_height()?;
        Some((at, eye))
    })?
}

impl mob_ai::StatefulGoal for Chase {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        current_target(world, mob).is_some()
    }

    fn start(&mut self, _: World<'_>, _: Entity<'_>) {
        self.timer = 0;
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Ok(ai), Some(view), Some((target, eyes))) =
            (mob_ai::require(), mob.view(), current_target(world, mob))
        else {
            return;
        };
        self.timer += 1;
        ai.look_at(mob, eyes);
        if magnitude(subtract(target, view.position)) > 2.0
            && mob.water_contact().is_some_and(|flags| flags.0)
        {
            ai.walk_to(mob, target, 1.6);
        }
        if self.timer > 300 {
            let mut state = Scan::read(mob);
            state.since_scan = 0;
            state.since_target = 5;
            state.closed = true;
            state.store(mob);
            ai.set_target(world, mob, None);
            ai.clear_retaliation(mob);
        }
    }
}

#[derive(Default)]
struct Fuse {
    elapsed: u8,
}

impl Fuse {
    fn advance(&mut self) -> bool {
        self.elapsed = self.elapsed.saturating_add(1);
        self.elapsed >= BURST_TICKS
    }
}

impl mob_ai::StatefulGoal for Fuse {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Some(view), Some((target, _))) = (mob.view(), current_target(world, mob)) else {
            return false;
        };
        if magnitude(subtract(target, view.position)) > 2.0 {
            return false;
        }
        let (Ok(ai), Ok(control)) = (mob_ai::require(), mob_ai::require_goal_control()) else {
            return false;
        };
        ai.target(mob).is_some_and(|id| {
            control.target_predicates(mob, id) & abi::native_target_predicate::CAN_ATTACK != 0
        })
    }

    fn should_continue(&mut self, _: World<'_>, mob: Entity<'_>) -> bool {
        mob.flags() & ENTITY_ALIVE != 0
    }

    fn start(&mut self, _: World<'_>, _: Entity<'_>) {
        // Neither Exploding nor explodeProgress are part of 2.0.2 mob NBT.
        // A newly loaded goal has a fresh clock without clearing its anchor.
        self.elapsed = 0;
    }

    fn tick(&mut self, _: World<'_>, mob: Entity<'_>) {
        if self.advance()
            && let Ok(effects) = moddedmc_api::effects::require()
        {
            // Select at detonation, not at ignition: this is the live medium
            // passed to 2.0.2 MineExplosion rather than a property of the map.
            let id = if mob.water_contact().is_some_and(|contact| contact.0) {
                "alexscaves:mine_guardian_explode"
            } else {
                "alexscaves:mine_guardian_land_explode"
            };
            let stop = "alexscaves:unmovable";
            let accepted = effects
                .fluid_transparent_mob_explosion_sound(
                    mob,
                    5.0,
                    stop,
                    ExplosionSound {
                        id,
                        volume: 4.0,
                        base_pitch: 0.7,
                        pitch_spread: 0.2,
                    },
                )
                .unwrap_or_else(|| effects.fluid_transparent_mob_explosion(mob, 5.0, stop));
            if accepted {
                // The engine authenticates the live direct source and excludes
                // it from damage. Only remove it after acceptance.
                mob.discard();
                return;
            }
        }
        if let Some(view) = mob.view() {
            let [x, y, z] = view.motion;
            mob.change(&abi::EntityChange {
                mask: abi::SET_MOTION,
                motion: [x * f64::from(0.3_f32), y, z * f64::from(0.3_f32)],
                ..Default::default()
            });
        }
    }
}

fn subtract(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}

fn magnitude(delta: [f64; 3]) -> f64 {
    delta.into_iter().map(|n| n * n).sum::<f64>().sqrt()
}

fn tether(world: World<'_>, guardian: Entity<'_>, anchor: Entity<'_>, link: Bond) {
    let (Some(view), Some(weight), Some(age)) = (guardian.view(), anchor.view(), anchor.age())
    else {
        return;
    };
    let Ok(entities) = entities::require() else {
        return;
    };
    let target = mob_ai::require().ok().and_then(|ai| ai.target(guardian));
    let chasing = target.and_then(|id| {
        entities.with_entity(world, id, |target| target.flags() & ENTITY_ALIVE != 0)
    }) == Some(true);
    let wet = guardian.water_contact().is_some_and(|flags| flags.0);
    let limit = if wet {
        f64::from(link.chain)
            + f64::from(age as f32 * 0.1 + f32::from(link.chain) * 0.5).sin() * 0.25
    } else {
        5.0
    } + if chasing { 5.0 } else { 0.0 };
    let mut motion = view.motion;
    if wet && !chasing {
        let phase = f64::from(age as f32 * 0.025 + f32::from(link.chain));
        let want = [
            weight.position[0] - f64::from(phase.sin() as f32 * 0.5),
            weight.position[1] + limit,
            weight.position[2] + f64::from(phase.cos() as f32 * 0.5),
        ];
        let lift = guardian
            .fluid_depths()
            .map_or(0.0, |depths| depths[0].min(1.0))
            * f64::from(0.005_f32);
        let diff = subtract(want, view.position);
        for i in 0..3 {
            motion[i] += diff[i] * lift;
        }
    }
    let distance = magnitude(subtract(weight.position, view.position));
    if distance > limit {
        let mut chain_from = weight.position;
        chain_from[1] += 1.0;
        let toward = subtract(chain_from, view.position);
        let normalization = magnitude(toward).max(1.0);
        let pull = ((distance - limit).min(1.0) * f64::from(0.1_f32)) / normalization;
        let drag = if chasing { 1.0 } else { f64::from(0.8_f32) };
        for i in 0..3 {
            motion[i] = motion[i] * drag + toward[i] * pull;
        }
    }
    if motion != view.motion {
        guardian.change(&abi::EntityChange {
            mask: abi::SET_MOTION,
            motion,
            ..Default::default()
        });
    }
}

pub(crate) fn actor_event(event: &Event<'_>) -> bool {
    if event.phase != Phase::Tick {
        return false;
    }
    let Some(guardian_uuid) = event.actor.data().as_deref().and_then(anchor_guardian) else {
        return false;
    };
    let anchor = event.actor.entity;
    if let Some(view) = anchor.view() {
        let mut motion = view.motion;
        if !view.on_ground {
            motion[1] -= 0.08;
        }
        anchor.change(&abi::EntityChange {
            mask: abi::SET_MOTION,
            motion,
            ..Default::default()
        });
        anchor.move_by(motion.map(|v| v * ANCHOR_DRAG));
        if let Some(moved) = anchor.view() {
            anchor.change(&abi::EntityChange {
                mask: abi::SET_MOTION,
                motion: moved.motion.map(|v| v * ANCHOR_DRAG),
                ..Default::default()
            });
        }
    }
    let (Ok(entities), Ok(mobs)) = (entities::require(), mobs::require()) else {
        return false;
    };
    let attached = mobs.by_uuid(event.world, &guardian_uuid).and_then(|id| {
        entities.with_entity(event.world, id, |guardian| {
            if mobs.kind(guardian) != Some(ID) || guardian.flags() & ENTITY_ALIVE == 0 {
                return false;
            }
            let Some(link) = Bond::read(guardian).filter(|link| link.anchor == event.actor.uuid)
            else {
                return false;
            };
            tether(event.world, guardian, anchor, link);
            true
        })
    });
    if attached != Some(true) && anchor.age().is_some_and(|age| age > 20) {
        let waiting = attached.is_none()
            && matches!(
                mobs::require_lookup().map(|lookup| lookup.lookup(event.world, guardian_uuid)),
                Ok(mobs::MobIdentity::Dormant(_) | mobs::MobIdentity::Unknown)
            );
        if !waiting {
            anchor.discard();
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::{Fuse, abi, dry_flop};

    #[test]
    fn released_flop_adds_motion_and_clears_ground_with_actor_yaw() {
        let motion = [2., -0.0784, -2.];
        let change = dry_flop(motion, [0., 0.5, 0.25]);
        assert_eq!(
            change.mask,
            abi::SET_MOTION | abi::SET_YAW | abi::SET_ON_GROUND
        );
        assert_eq!(
            change.motion,
            [
                motion[0] - f64::from(0.6_f32),
                motion[1] + f64::from(0.6_f32),
                motion[2]
            ]
        );
        assert_eq!(change.yaw, 90.);
        assert!(!change.on_ground);
    }

    #[test]
    fn twenty_live_ticks_reach_full_windup() {
        let mut fuse = Fuse::default();
        for _ in 0..19 {
            assert!(!fuse.advance());
        }
        assert!(fuse.advance());
    }
}
