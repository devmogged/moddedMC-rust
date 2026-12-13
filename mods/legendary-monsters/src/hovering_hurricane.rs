use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::death_drop_flags,
    content::World,
    entities::{ENTITY_ALIVE, ENTITY_BLOCKING, ENTITY_LIVING, ENTITY_PLAYER, Entity, EntityView},
    mob_ai::{Goal, goal_control, goal_phase},
    mobs::{self, MobLoot, MobsExtension},
    native_entity::{Event, Phase, Spawn},
};

use crate::{
    CONTENT, EFFECTS, ENTITIES, MOB_AI, MOBS, actors, ancient_guardian::combat, arena,
    haunted_guard,
};

pub const ID: &str = "legendary_monsters:hovering_hurricane";
const CLOUD_GOLEM: &str = "legendary_monsters:cloud_golem";
const TARGET: u64 = 0x4c4d_9700;
const ATTACK: u64 = 0x4c4d_9701;
const CHASE: u64 = 0x4c4d_9702;
const FOLLOW_RANGE: f64 = 20.0;
const TORNADO_LIFETIME: u8 = 117;
const TORNADO_NO_HIT_LIFETIME: u8 = 100;
const TORNADO_WIDTH: f32 = 1.5;
const TORNADO_HEIGHT: f32 = 3.0;
const TORNADO_DRAG: f64 = 0.85_f32 as f64;
const TORNADO_ACCELERATION: f64 = 0.1;
pub const PAYLOAD: &[u8; 5] = b"LMTO\x01";

static STATE: arena::Runtime<State> = arena::Runtime::new();
static LOOT: OnceLock<MobLoot> = OnceLock::new();

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Attack {
    #[default]
    Idle,
    Slam,
    Shoot,
}

impl Attack {
    const fn duration(self) -> u8 {
        match self {
            Self::Idle => 0,
            Self::Slam => 40,
            Self::Shoot => 45,
        }
    }
}

#[derive(Clone, Copy, Default)]
struct State {
    targeting: arena::TargetState,
    pending: Attack,
    attack: Attack,
    frame: u8,
    shoot_cooldown: u8,
    repath: u64,
}

#[derive(Clone, Copy)]
struct Tornado {
    owner: [u8; 16],
    yaw: f32,
    damage: f32,
    age: u8,
    caught: bool,
    burning: bool,
}

impl Tornado {
    fn encode(self) -> [u8; 32] {
        let mut bytes = [0; 32];
        bytes[..5].copy_from_slice(PAYLOAD);
        bytes[5..21].copy_from_slice(&self.owner);
        bytes[21..25].copy_from_slice(&self.yaw.to_le_bytes());
        bytes[25..29].copy_from_slice(&self.damage.to_le_bytes());
        bytes[29..].copy_from_slice(&[self.age, u8::from(self.caught), u8::from(self.burning)]);
        bytes
    }

    fn decode(data: &[u8]) -> Option<Self> {
        let data: &[u8; 32] = data.try_into().ok()?;
        let yaw = f32::from_le_bytes(data[21..25].try_into().ok()?);
        let damage = f32::from_le_bytes(data[25..29].try_into().ok()?);
        let [age, caught, burning] = data[29..].try_into().ok()?;
        (yaw.is_finite() && damage.is_finite() && damage >= 0.0 && age <= TORNADO_LIFETIME)
            .then_some(Self {
                owner: data[5..21].try_into().ok()?,
                yaw,
                damage,
                age,
                caught: caught != 0,
                burning: burning != 0,
            })
    }
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    let loot = mobs::require_loot()?;
    loot.require_immediate_death_drop_flags()?;
    let _ = LOOT.set(loot);
    mobs::require()?.require_extension(MobsExtension::ControlledProjectiles)?;
    Ok(())
}

fn chance(mob: Entity<'_>) -> bool {
    mob.combat_random_float()
        .is_some_and(|roll| roll * 40.0 < 16.0)
}

fn attack(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    match phase {
        goal_phase::CAN_START => {
            let (Some(view), Some((_, at))) = (mob.view(), haunted_guard::target(world, mob))
            else {
                return false;
            };
            let distance = arena::distance_squared(view.position, at).sqrt();
            STATE.with(mob, |state| {
                state.pending = if distance < 3.5 && chance(mob) {
                    Attack::Slam
                } else if distance < 15.0 && chance(mob) && state.shoot_cooldown == 0 {
                    Attack::Shoot
                } else {
                    Attack::Idle
                };
                state.pending != Attack::Idle
            }) == Some(true)
        }
        goal_phase::CONTINUE => {
            STATE.with(mob, |state| state.frame < state.attack.duration()) == Some(true)
        }
        goal_phase::START => {
            STATE.with(mob, |state| {
                state.attack = state.pending;
                state.frame = 0;
            });
            arena::hold(mob);
            false
        }
        goal_phase::TICK => {
            attack_frame(world, mob);
            false
        }
        goal_phase::STOP => {
            STATE.with(mob, |state| {
                if state.attack == Attack::Shoot {
                    state.shoot_cooldown = 40;
                }
                state.attack = Attack::Idle;
            });
            false
        }
        _ => false,
    }
}

fn attack_frame(world: World<'_>, mob: Entity<'_>) {
    let (Some(ai), Some(mobs), Some(effects), Some(view), Some((attack, frame))) = (
        MOB_AI.get(),
        MOBS.get(),
        EFFECTS.get(),
        mob.view(),
        STATE.with(mob, |state| {
            state.frame += 1;
            (state.attack, state.frame)
        }),
    ) else {
        return;
    };
    let target = haunted_guard::target(world, mob);
    if let Some((_, at)) = target {
        combat::face(mob, view.position, at);
    }
    match (attack, frame) {
        (Attack::Slam, 7) => {
            effects.play_sound(
                world,
                view.position,
                "legendary_monsters:posessed_paladin_swing",
                5,
                1.0,
                2.0,
            );
        }
        (Attack::Slam, 15) => {
            effects.play_sound(
                world,
                view.position,
                "minecraft:entity.dragon_fireball.explode",
                5,
                2.0,
                1.0,
            );
            arena::sweep(world, mob, 4.5, 3.0, 180.0, |victim, _, _| {
                if !matches!(mobs.kind(victim), Some(ID | CLOUD_GOLEM)) {
                    ai.attack(world, mob, victim.id(), 13.0);
                }
            });
        }
        (Attack::Shoot, 13) => {
            effects.play_sound(
                world,
                view.position,
                "minecraft:entity.wither.shoot",
                5,
                1.0,
                1.0,
            );
            let max_health = target
                .and_then(|(target, _)| {
                    ENTITIES.get()?.with_entity(world, target, |entity| {
                        mobs.health(entity).map(|(_, max)| max)
                    })?
                })
                .unwrap_or_default();
            spawn_tornado(
                world,
                mob,
                mob.view().unwrap_or(view),
                10.0 + max_health * 0.05,
            );
        }
        _ => {}
    }
}

fn spawn_tornado(world: World<'_>, mob: Entity<'_>, view: EntityView, damage: f32) {
    let Some(owner) = MOBS.get().and_then(|mobs| mobs.uuid(mob)) else {
        return;
    };
    let theta = f64::from(view.body_yaw).to_radians() + 1.0;
    actors::spawn(
        world,
        &Spawn {
            uuid: actors::uuid(),
            position: [
                view.position[0] + theta.cos(),
                view.position[1] + 0.3,
                view.position[2] + theta.sin(),
            ],
            width: TORNADO_WIDTH,
            height: TORNADO_HEIGHT,
            physics: false,
            data: &Tornado {
                owner,
                yaw: view.body_yaw,
                damage,
                age: 0,
                caught: false,
                burning: false,
            }
            .encode(),
        },
    );
}

fn tornado_fire(world: World<'_>, at: [f64; 3]) -> bool {
    let Some(content) = CONTENT.get() else {
        return false;
    };
    let [x, y, z] = at.map(|axis| axis.floor() as i32);
    let positions = [y, y.saturating_sub(1)].map(|y| Pos { x, y, z });
    let mut states = [moddedmc_api::content::UNLOADED_STATE; 2];
    world.read(&positions, &mut states)
        && states.into_iter().any(|state| {
            content
                .describe_state(state)
                .is_some_and(|state| state.split('[').next() == Some("minecraft:fire"))
        })
}

pub fn tick_tornado(event: Event<'_>, data: &[u8]) -> bool {
    if event.phase != Phase::Tick {
        return false;
    }
    let actor = event.actor.entity;
    let (Some(mut tornado), Some(mobs), Some(entities), Some(effects), Some(body), Some(own)) = (
        Tornado::decode(data),
        MOBS.get(),
        ENTITIES.get(),
        EFFECTS.get(),
        actor.body(),
        actor.view(),
    ) else {
        actor.discard();
        return false;
    };
    let world = event.world;
    let owner = mobs.by_uuid(world, &tornado.owner);
    if tornado.age >= TORNADO_LIFETIME
        || tornado.age >= TORNADO_NO_HIT_LIFETIME && !tornado.caught
        || owner.is_some_and(|id| {
            entities.with_entity(world, id, |entity| entity.flags() & ENTITY_ALIVE == 0)
                == Some(true)
        })
    {
        for rider in mobs.passengers(actor) {
            entities.with_entity(world, rider, |rider| rider.stop_riding());
        }
        actor.discard();
        return false;
    }
    tornado.age += 1;
    tornado.burning |= tornado_fire(world, own.position);
    if let Some(owner) = owner {
        let range = [0.75, f64::from(TORNADO_HEIGHT), 0.75];
        let min = std::array::from_fn(|axis| body.min[axis] - range[axis]);
        let max = std::array::from_fn(|axis| body.max[axis] + range[axis]);
        entities.with_entity(world, owner, |source| {
            for id in entities.entities_matching(
                world,
                min,
                max,
                owner,
                moddedmc_api::entities::ENTITY_HANGING
                    | moddedmc_api::entities::ENTITY_PUSH_IGNORED
                    | moddedmc_api::abi::ENTITY_NON_LIVING,
            ) {
                entities.with_entity(world, id, |victim| {
                    let Some(view) = victim.view() else { return };
                    let player = view.kind & ENTITY_PLAYER != 0;
                    if view.kind & ENTITY_LIVING == 0
                        || victim.flags() & ENTITY_ALIVE == 0
                        || victim.vehicle().is_some()
                        || mobs.allied(source, victim)
                        || player
                            && (tornado.caught || matches!(mobs.game_mode(victim), Some(1 | 3)))
                    {
                        return;
                    }
                    if !victim.start_riding(actor.id(), false) {
                        victim.set_position([
                            own.position[0],
                            own.position[1] + 3.0,
                            own.position[2],
                        ]);
                    }
                    if tornado.burning {
                        mobs.set_on_fire(victim, 60);
                    }
                    if !tornado.caught
                        && (!player || victim.flags() & ENTITY_BLOCKING == 0)
                        && haunted_guard::target(world, source).is_some()
                    {
                        mobs.hurt_from(
                            victim,
                            actor,
                            source,
                            "minecraft:mob_projectile",
                            tornado.damage,
                        );
                    }
                    tornado.caught = true;
                });
            }
        });
    }
    if !tornado.caught {
        let speed = |age| {
            TORNADO_ACCELERATION * TORNADO_DRAG * (1.0 - TORNADO_DRAG.powi(age))
                / (1.0 - TORNADO_DRAG)
        };
        let age = i32::from(tornado.age);
        let yaw = f64::from(tornado.yaw).to_radians();
        let distance = speed(age - 1) + speed(age);
        actor.move_by([-yaw.sin() * distance, 0.0, yaw.cos() * distance]);
    }
    effects.particles(
        world,
        if tornado.burning {
            "minecraft:flame"
        } else {
            "minecraft:cloud"
        },
        own.position,
        [0.5, 1.0, 0.5],
        0.04,
        4,
    );
    event.actor.set_data(&tornado.encode());
    false
}

fn death(_: World<'_>, mob: Entity<'_>) {
    if let Some(loot) = LOOT.get() {
        loot.set_immediate_death_drop_flags(
            mob,
            death_drop_flags::GLOWING | death_drop_flags::EXTENDED_LIFETIME,
        );
    }
}

pub const fn owns_goal(key: u64) -> bool {
    matches!(key, TARGET | ATTACK | CHASE)
}

pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    match key {
        TARGET => {
            if phase == goal_phase::TICK
                && let Some(targeting) = STATE.with(mob, |state| {
                    state.shoot_cooldown = state.shoot_cooldown.saturating_sub(1);
                    state.targeting
                })
            {
                if let (Some(ai), Some(mobs), Some(entities), Some((id, _))) = (
                    MOB_AI.get(),
                    MOBS.get(),
                    ENTITIES.get(),
                    haunted_guard::target(world, mob),
                ) && entities
                    .with_entity(world, id, |target| mobs.kind(target) == Some(CLOUD_GOLEM))
                    == Some(true)
                {
                    ai.set_target(world, mob, None);
                }
                let targeting = arena::select_target_in_range(
                    world,
                    mob,
                    targeting,
                    2,
                    FOLLOW_RANGE,
                    arena::player_and_golem_priority,
                );
                STATE.with(mob, |state| state.targeting = targeting);
            }
            matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        }
        ATTACK => attack(phase, world, mob),
        CHASE => arena::chase(
            phase,
            world,
            mob,
            false,
            || STATE.with(mob, |state| state.repath).unwrap_or(u64::MAX),
            |repath| {
                STATE.with(mob, |state| state.repath = repath);
            },
        ),
        _ => false,
    }
}

pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = RegistrationError::InvalidDefinition;
    let ai = MOB_AI.get().ok_or(missing)?;
    EFFECTS.get().ok_or(missing)?.mob_sounds(
        registry,
        ID,
        "legendary_monsters:cloud_golem_ambient",
        "legendary_monsters:cloud_golem_hurt",
        "legendary_monsters:cloud_golem_death",
        "minecraft:block.stone.step",
    )?;
    MOBS.get().ok_or(missing)?.on_death(registry, ID, death)?;
    mobs::require_policies()
        .map_err(|_| missing)?
        .set_base_experience_reward(registry, ID, 5)?;
    for (key, priority, controls) in [
        (TARGET, 1, goal_control::TARGET),
        (
            ATTACK,
            1,
            goal_control::MOVE | goal_control::LOOK | goal_control::JUMP,
        ),
        (CHASE, 2, goal_control::MOVE | goal_control::LOOK),
    ] {
        ai.add_goal(
            registry,
            &Goal {
                kind: ID,
                key,
                priority,
                controls,
            },
        )?;
    }
    Ok(())
}
