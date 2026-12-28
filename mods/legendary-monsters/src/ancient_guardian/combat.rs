use std::{collections::HashMap, sync::OnceLock};

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::World,
    effects::{EffectCategory, EffectModifier, EffectModifierOperation},
    entities::{
        ENTITY_ALIVE, ENTITY_BLOCKING, ENTITY_LIVING, ENTITY_PLAYER, Entity, EntityChange,
        EntityView, SET_BODY_YAW, SET_HEAD_YAW, SET_MOTION, SET_YAW,
    },
    equipment::Equipment,
    mob_ai::goal_phase,
};

use crate::{EFFECTS, ENTITIES, MOB_AI, MOBS, arena};

use super::{ID, distance_squared, sleeping, target, with_lifecycle};

pub(super) const ATTACK: u64 = 0x4c4d_9005;
const STUN: &str = "legendary_monsters:stun";
const STUN_TIMER: &str = "legendary_monsters:guardian_stun";
const SMASH_COOLDOWN: u8 = 100;
const SMASH_ANCHOR_COOLDOWN: u8 = 60;
const LEAP_COOLDOWN: u8 = 200;
const HOSTILE_SOUND: u8 = 5;
const OFF_HAND_SLOT: u32 = 40;

static EQUIPMENT: OnceLock<Equipment> = OnceLock::new();

#[derive(Clone, Copy, Default, Eq, PartialEq)]
enum Attack {
    #[default]
    Idle,
    PrepareLeap,
    Airborne,
    Land,
    Smash,
    Stun,
    Combo,
    Grab,
}

impl Attack {
    const fn clip(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::PrepareLeap => "jump2",
            Self::Airborne => "jump3",
            Self::Land => "jump4",
            Self::Smash => "attack4",
            Self::Stun => "attack3",
            Self::Combo => "attackcombo1",
            Self::Grab => "grab",
        }
    }

    fn duration(self) -> u8 {
        match self {
            Self::Idle => 0,
            Self::PrepareLeap | Self::Land => 20,
            Self::Airborne => 100,
            Self::Smash => 78,
            Self::Stun => 48,
            Self::Combo => 90,
            Self::Grab => 75,
        }
    }

    fn look_until(self) -> u8 {
        match self {
            Self::PrepareLeap => 10,
            Self::Airborne => 100,
            Self::Smash | Self::Stun => 15,
            Self::Combo => 64,
            _ => 0,
        }
    }
}

#[derive(Default)]
pub(super) struct Combat {
    attack: Attack,
    pending: Attack,
    frame: u8,
    smash: u8,
    anchor: u8,
    stun: u8,
}

impl Combat {
    pub(super) fn load(mob: Entity<'_>) -> Self {
        let stun = mob
            .data(STUN_TIMER)
            .and_then(|bytes| fastnbt::from_bytes::<HashMap<String, i32>>(&bytes).ok())
            .and_then(|fields| u8::try_from(*fields.get("StunCooldown")?).ok())
            .unwrap_or_default();
        Self {
            stun,
            ..Self::default()
        }
    }

    pub(super) fn advance_cooldowns(&mut self) -> Option<u8> {
        self.smash = self.smash.saturating_sub(1);
        self.anchor = self.anchor.saturating_sub(1);
        let last = self.stun;
        // Ancient_GuardianEntity.tick decrements this on both sides of super.tick().
        self.stun = self.stun.saturating_sub(2);
        (last != self.stun).then_some(self.stun)
    }

    pub(super) fn is_idle(&self) -> bool {
        self.attack == Attack::Idle
    }

    fn enter(&mut self, attack: Attack) {
        self.attack = attack;
        self.frame = 0;
    }

    fn end(&mut self) -> Option<u8> {
        let save = match self.attack {
            Attack::Smash => {
                self.smash = SMASH_COOLDOWN;
                None
            }
            Attack::Stun => {
                self.anchor = SMASH_ANCHOR_COOLDOWN;
                None
            }
            Attack::Land => {
                self.stun = LEAP_COOLDOWN;
                Some(self.stun)
            }
            _ => None,
        };
        self.enter(Attack::Idle);
        save
    }
}

pub(super) fn save_stun(mob: Entity<'_>, stun: u8) {
    if stun == 0 {
        mob.set_data(STUN_TIMER, &[]);
    } else if let Ok(nbt) = fastnbt::to_bytes(&HashMap::from([("StunCooldown", i32::from(stun))])) {
        mob.set_data(STUN_TIMER, &nbt);
    }
}

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    let equipment = moddedmc_api::equipment::require()?;
    equipment.require_player_stack_cooldown()?;
    let _ = EQUIPMENT.set(equipment);
    Ok(())
}

pub(super) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let effects = EFFECTS.get().ok_or(RegistrationError::InvalidDefinition)?;
    effects.register_custom_effect(
        registry,
        STUN,
        EffectCategory::Harmful,
        0,
        &[
            EffectModifier {
                attribute: "minecraft:movement_speed",
                id: "legendary_monsters:move_speed",
                amount: -1.0,
                operation: EffectModifierOperation::AddValue,
            },
            EffectModifier {
                attribute: "minecraft:attack_speed",
                id: "legendary_monsters:attack_speed",
                amount: -1.0,
                operation: EffectModifierOperation::AddValue,
            },
            EffectModifier {
                attribute: "minecraft:jump_strength",
                id: "legendary_monsters:stun",
                amount: -1.0,
                operation: EffectModifierOperation::AddMultipliedTotal,
            },
        ],
        |_, _, _| true,
    )
}

fn choose(world: World<'_>, distance: f64, smash: u8, anchor: u8, stun: u8) -> Attack {
    if distance > 5.0
        && distance < 6.5
        && world.random_int(40).is_some_and(|roll| roll < 16)
        && stun == 0
    {
        Attack::PrepareLeap
    } else if distance < 5.0
        && world.random_int(40).is_some_and(|roll| roll < 16)
        && anchor == 0
        && smash > 0
    {
        Attack::Stun
    } else if distance < 6.0 && world.random_int(100).is_some_and(|roll| roll < 16) && smash == 0 {
        Attack::Smash
    } else if distance < 5.0 {
        Attack::Combo
    } else {
        Attack::Idle
    }
}

pub(super) fn goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    match phase {
        goal_phase::CAN_START => {
            if sleeping(mob) {
                return false;
            }
            let (Some(own), Some((_, at)), Some((smash, anchor, stun))) = (
                mob.view(),
                target(world, mob),
                with_lifecycle(mob, |state| {
                    (state.combat.smash, state.combat.anchor, state.combat.stun)
                }),
            ) else {
                return false;
            };
            let selected = choose(
                world,
                distance_squared(own.position, at).sqrt(),
                smash,
                anchor,
                stun,
            );
            with_lifecycle(mob, |state| state.combat.pending = selected);
            selected != Attack::Idle
        }
        goal_phase::CONTINUE => {
            with_lifecycle(mob, |state| {
                let combat = &state.combat;
                let duration = combat.attack.duration();
                match combat.attack {
                    Attack::Idle => false,
                    Attack::PrepareLeap | Attack::Airborne | Attack::Land | Attack::Grab => {
                        combat.frame <= duration
                    }
                    _ => combat.frame < duration,
                }
            }) == Some(true)
        }
        goal_phase::START => {
            if let Some(attack) = with_lifecycle(mob, |state| {
                state.combat.enter(state.combat.pending);
                state.combat.attack
            }) {
                arena::show(world, mob, attack.clip(), "");
            }
            false
        }
        goal_phase::STOP => {
            if let Some(stun) = with_lifecycle(mob, |state| state.combat.end()).flatten() {
                save_stun(mob, stun);
            }
            arena::show(world, mob, "idle", "");
            false
        }
        goal_phase::TICK => {
            tick(world, mob);
            false
        }
        _ => false,
    }
}

fn tick(world: World<'_>, mob: Entity<'_>) {
    let Some(own) = mob.view() else { return };
    let Some((attack, frame)) = with_lifecycle(mob, |state| {
        let combat = &mut state.combat;
        if combat.attack == Attack::PrepareLeap && combat.frame >= Attack::PrepareLeap.duration() {
            combat.enter(Attack::Airborne);
        }
        (combat.attack, combat.frame)
    }) else {
        return;
    };
    if attack == Attack::Airborne && (own.on_ground || feet_in_fluid(world, own)) {
        with_lifecycle(mob, |state| state.combat.enter(Attack::Land));
        arena::show(world, mob, Attack::Land.clip(), "");
        return;
    }
    if attack == Attack::Airborne && frame == 0 {
        arena::show(world, mob, attack.clip(), "");
    }
    let target = target(world, mob);
    if frame < attack.look_until()
        && let Some((_, at)) = target
    {
        face(mob, own.position, at);
    }
    if let (Attack::Stun, 0..=47, Some((id, _)), Some(mobs), Some(entities)) =
        (attack, frame, target, MOBS.get(), ENTITIES.get())
    {
        entities.with_entity(world, id, |player| {
            if player.as_player().is_some() {
                mobs.message(
                    player,
                    "§cAncient Guardian is preparing a Stun Attack!",
                    true,
                );
            }
        });
    }
    let mut grab = false;
    match (attack, frame) {
        (Attack::PrepareLeap, 17) => {
            if let Some((_, at)) = target {
                face(mob, own.position, at);
                let length = distance_squared(own.position, at).sqrt();
                if length > f64::EPSILON {
                    let [x, y, z] = own.motion;
                    motion(
                        mob,
                        [
                            x + (at[0] - own.position[0]) * 0.9 / length,
                            y + 1.0,
                            z + (at[2] - own.position[2]) * 0.9 / length,
                        ],
                    );
                }
            }
        }
        (Attack::Stun | Attack::Smash, 15) | (Attack::Combo, 13) => {
            sound(world, own, "legendary_monsters:anchor_swing1");
        }
        (Attack::Combo, 36) => {
            if own.on_ground
                && target.is_some_and(|(_, at)| distance_squared(own.position, at) > 16.0)
            {
                let (sin, cos) = f64::from(own.yaw).to_radians().sin_cos();
                let [x, y, z] = own.motion;
                motion(mob, [x * 1.3 - sin * 1.6, y, z * 1.3 + cos * 1.6]);
            }
            sound(world, own, "legendary_monsters:anchor_swing2");
        }
        (Attack::Combo, 65) => sound(world, own, "legendary_monsters:anchor_swing2"),
        (Attack::Grab, _) => grab_motion(world, mob, own, target, frame),
        _ => {}
    }
    if let Some(hit) = hit_at(attack, frame)
        && (attack != Attack::Grab
            || target.is_some_and(|(_, at)| distance_squared(own.position, at) < 36.0))
    {
        grab = area_attack(world, mob, own, attack, hit, target.map(|(id, _)| id));
        if matches!((attack, frame), (Attack::Land, 2) | (Attack::Combo, 68)) {
            sound(world, own, "legendary_monsters:anchor_slam");
        }
    }
    with_lifecycle(mob, |state| {
        if grab {
            state.combat.smash = SMASH_COOLDOWN;
            state.combat.enter(Attack::Grab);
        } else {
            state.combat.frame = frame.saturating_add(1);
        }
    });
    if grab {
        arena::show(world, mob, Attack::Grab.clip(), "");
    }
}

#[derive(Clone, Copy)]
struct Hit {
    radius: f64,
    height: f64,
    arc: f64,
    damage: f32,
    shield_ticks: u32,
    launch: bool,
}

fn hit_at(attack: Attack, frame: u8) -> Option<Hit> {
    let (radius, height, arc, damage, shield_ticks, launch) = match (attack, frame) {
        (Attack::Land, 2) => (6.0, 6.0, 360.0, 16.0, 100, true),
        (Attack::Smash, 20) => (6.5, 4.0, 180.0, 5.0, 0, false),
        (Attack::Stun, 20) => (6.5, 4.0, 100.0, 16.0, 40, true),
        (Attack::Combo, 18) => (6.5, 4.0, 75.0, 14.0, 40, false),
        (Attack::Combo, 41) => (6.5, 4.0, 75.0, 15.0, 40, false),
        (Attack::Combo, 68) => (7.0, 4.0, 160.0, 17.0, 80, true),
        (Attack::Grab, 16) => (6.0, 6.0, 360.0, 14.0, 100, false),
        (Attack::Grab, 42) => (6.0, 6.0, 360.0, 15.0, 100, false),
        (Attack::Grab, 67) => (6.0, 6.0, 360.0, 16.0, 100, false),
        _ => return None,
    };
    Some(Hit {
        radius,
        height,
        arc,
        damage,
        shield_ticks,
        launch,
    })
}

fn area_attack(
    world: World<'_>,
    mob: Entity<'_>,
    own: EntityView,
    attack: Attack,
    hit: Hit,
    target: Option<i32>,
) -> bool {
    let (Some(entities), Some(mobs), Some(ai), Some(body)) =
        (ENTITIES.get(), MOBS.get(), MOB_AI.get(), mob.body())
    else {
        return false;
    };
    let dimensions = [hit.radius, hit.height, hit.radius];
    let min = std::array::from_fn(|i| body.min[i] - dimensions[i]);
    let max = std::array::from_fn(|i| body.max[i] + dimensions[i]);
    let mut should_grab = false;
    for id in entities.entities_matching(
        world,
        min,
        max,
        mob.id(),
        moddedmc_api::entities::ENTITY_HANGING
            | moddedmc_api::entities::ENTITY_PUSH_IGNORED
            | moddedmc_api::abi::ENTITY_NON_LIVING,
    ) {
        entities.with_entity(world, id, |victim| {
            let (Some(view), Some(body)) = (victim.view(), victim.body()) else {
                return;
            };
            if view.kind & ENTITY_LIVING == 0
                || victim.flags() & ENTITY_ALIVE == 0
                || mobs.kind(victim) == Some(ID)
                || mobs.allied(mob, victim)
            {
                return;
            }
            let [x, y, z] = std::array::from_fn(|i| view.position[i] - own.position[i]);
            let half_width = (body.max[0] - body.min[0]) * 0.5;
            let horizontal = x.hypot(z);
            let relative = (z.atan2(x).to_degrees() - 90.0).rem_euclid(360.0)
                - f64::from(own.body_yaw).rem_euclid(360.0);
            let angle = hit.arc * 0.5;
            if horizontal.hypot(y) > hit.radius + half_width
                || y > hit.height
                || !((horizontal <= hit.radius && relative.abs() <= angle)
                    || relative.abs() >= 360.0 - angle)
            {
                return;
            }
            let hurt = ai.attack(world, mob, id, hit.damage);
            let blocking = victim.flags() & ENTITY_BLOCKING != 0;
            if hit.launch
                && hurt
                && let Some(after) = victim.view()
            {
                let [vx, vy, vz] = after.motion;
                let scale = 2.0 / horizontal.powi(2).max(1.0e-4);
                motion(victim, [vx + x * scale, vy + 0.5, vz + z * scale]);
            }
            if attack == Attack::Stun {
                let player = view.kind & ENTITY_PLAYER != 0;
                if !player || !blocking {
                    victim.add_effect(STUN, if player { 40 } else { 80 }, 0, false, true);
                }
                sound(world, own, "minecraft:block.anvil.place");
            }
            if blocking && hit.shield_ticks > 0 {
                disable_shield(victim, hit.shield_ticks);
            }
            if attack == Attack::Smash
                && hurt
                && let Some(target) = target
            {
                should_grab |= entities.with_entity(world, target, |actor| {
                    actor.flags() & ENTITY_BLOCKING == 0
                        && (actor.as_player().is_some() || mob.vehicle().is_none())
                }) == Some(true);
            }
            match attack {
                Attack::Smash => sound(world, own, "legendary_monsters:posessed_paladin_attack"),
                Attack::Stun | Attack::Combo => sound(world, own, "legendary_monsters:anchor_hit"),
                _ => {}
            }
        });
    }
    should_grab
}

pub(crate) fn disable_shield(victim: Entity<'_>, ticks: u32) {
    let Some(equipment) = EQUIPMENT.get() else {
        return;
    };
    if victim.as_player().is_none() {
        return;
    }
    let Some(main_hand) = equipment
        .living_use_state(victim)
        .and_then(|state| state.main_hand)
    else {
        return;
    };
    let slot = if main_hand {
        let Some(slot) = victim.player_selected_slot() else {
            return;
        };
        slot
    } else {
        OFF_HAND_SLOT
    };
    equipment.player_stack_cooldown(victim, slot, Some(ticks));
}

fn grab_motion(
    world: World<'_>,
    mob: Entity<'_>,
    own: EntityView,
    target: Option<(i32, [f64; 3])>,
    frame: u8,
) {
    const POSITIONS: &[(u8, u8, i32)] = &[
        (3, 6, 1),
        (6, 9, 2),
        (9, 12, 3),
        (12, 13, 2),
        (13, 14, 1),
        (14, 20, -1),
        (20, 23, 1),
        (23, 26, 2),
        (26, 33, 3),
        (33, 36, 2),
        (36, 39, 1),
        (42, 46, -1),
        (46, 49, 1),
        (52, 55, 2),
        (55, 61, 3),
        (61, 64, 2),
        (64, 66, 1),
        (66, 69, -1),
    ];
    let (Some((id, at)), Some(entities)) = (target, ENTITIES.get()) else {
        return;
    };
    if distance_squared(own.position, at) >= 64.0 {
        return;
    }
    let Some((_, _, height)) = POSITIONS
        .iter()
        .find(|&&(first, last, _)| (first..=last).contains(&frame))
    else {
        return;
    };
    entities.with_entity(world, id, |victim| {
        let player = victim.as_player();
        let (radius, height) = if player.is_some() {
            (if *height == 3 { 1.0 } else { 2.0 }, f64::from(*height))
        } else {
            (
                match height {
                    3 => 0.0,
                    2 => 0.5,
                    1 => 1.0,
                    _ => 2.0,
                },
                f64::from((*height).max(0)),
            )
        };
        let (sin, cos) = f64::from(own.body_yaw).to_radians().sin_cos();
        let destination = [
            own.position[0] - radius * sin + 0.5,
            own.position[1] + height,
            own.position[2] + radius * cos - 0.5 * sin,
        ];
        if let Some(player) = player {
            if let Some(dimension) = world.dimension_id() {
                let [x, y, z] = std::array::from_fn(|i| at[i] + (destination[i] - at[i]) * 0.2);
                player.teleport(dimension, x, y, z, None);
            }
        } else {
            victim.set_position(destination);
        }
    });
    motion(mob, [0.0, own.motion[1], 0.0]);
}

fn feet_in_fluid(world: World<'_>, own: EntityView) -> bool {
    let [x, y, z] = own.position.map(|axis| axis.floor() as i32);
    world
        .fluid_id(Pos { x, y: y - 1, z })
        .is_some_and(|fluid| fluid != "minecraft:empty")
}

pub(crate) fn motion(entity: Entity<'_>, motion: [f64; 3]) {
    entity.change(&EntityChange {
        mask: SET_MOTION,
        motion,
        ..EntityChange::default()
    });
}

pub(crate) fn face(mob: Entity<'_>, from: [f64; 3], to: [f64; 3]) {
    let yaw = ((to[2] - from[2]).atan2(to[0] - from[0]).to_degrees() - 90.0) as f32;
    mob.change(&EntityChange {
        mask: SET_YAW | SET_BODY_YAW | SET_HEAD_YAW,
        yaw,
        body_yaw: yaw,
        head_yaw: yaw,
        ..EntityChange::default()
    });
    if let Some(ai) = MOB_AI.get() {
        ai.look_at(mob, to);
    }
}

fn sound(world: World<'_>, own: EntityView, sound: &str) {
    if let Some(effects) = EFFECTS.get() {
        effects.play_sound(world, own.position, sound, HOSTILE_SOUND, 1.0, 1.0);
    }
}
