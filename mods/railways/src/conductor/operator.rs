//! Ordinary grounded default-conductor redstone operation.
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    connectionless_player::{self, Action, Pose},
    content::{self, World, WorldExtension},
    entities::{self, EntitiesExtension, Entity},
    equipment,
    mob_ai::{self, Goal, MobAiExtension, goal_control, goal_phase},
    mobs::{self, MobsExtension},
    stacks, tags,
};
use serde::{Deserialize, Serialize};

use super::{Job, KIND, load};

const PONDER: u64 = 1;
const LOOKED_AT: u64 = 2;
const TARGET: &str = "railways:conductor_target";

// Released ConductorEntity.FAKE_PLAYER_PROFILE. The ordinary lever and button
// action owns no inventory; the detached actor is needed only for this use.
const PROFILE: [u8; 16] = [
    0xb0, 0xfa, 0xde, 0xe5, 0x44, 0x11, 0x34, 0x75, 0xad, 0xd0, 0xc4, 0xea, 0x7e, 0x30, 0xd0, 0x50,
];

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
struct Target {
    x: i32,
    y: i32,
    z: i32,
}

impl From<Pos> for Target {
    fn from(Pos { x, y, z }: Pos) -> Self {
        Self { x, y, z }
    }
}

impl Target {
    fn pos(self) -> Pos {
        let Self { x, y, z } = self;
        Pos { x, y, z }
    }

    fn corner(self) -> [f64; 3] {
        [f64::from(self.x), f64::from(self.y), f64::from(self.z)]
    }
}

pub(super) fn start() -> Result<(), InterfaceUnavailable> {
    content::require()?.require_extension(WorldExtension::DescribeState)?;
    content::require()?.require_extension(WorldExtension::Outline)?;
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::Data)?;
    entities.require_extension(EntitiesExtension::Movement)?;
    entities.require_extension(EntitiesExtension::Players)?;
    equipment::require()?.require_living_armor()?;
    let mobs = mobs::require()?;
    mobs.require_extension(MobsExtension::Taming)?;
    mobs.require_extension(MobsExtension::CombatHistory)?;
    stacks::require()?;
    mob_ai::require()?.require_extension(MobAiExtension::DirectionalSensing)?;
    tags::require()?;
    connectionless_player::require()?;
    Ok(())
}

pub(super) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let ai = mob_ai::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    ai.on_goal(goal)?;
    for (key, priority) in [(PONDER, 1), (LOOKED_AT, 2)] {
        ai.add_goal(
            registry,
            &Goal {
                kind: KIND,
                key,
                priority,
                controls: goal_control::REDUCED_TICK,
            },
        )?;
    }
    Ok(())
}

fn eye(entity: Entity<'_>) -> Option<[f64; 3]> {
    let mut eye = entity.view()?.position;
    eye[1] += entity.eye_height()?;
    Some(eye)
}

fn saved_target(mob: Entity<'_>) -> Option<Target> {
    fastnbt::from_bytes(&mob.data(TARGET)?).ok()
}

fn save_target(mob: Entity<'_>, target: Target) -> bool {
    fastnbt::to_bytes(&target).is_ok_and(|bytes| mob.set_data(TARGET, &bytes))
}

fn usable(content: content::Content, state: u32) -> bool {
    if state == content::UNLOADED_STATE {
        return false;
    }
    let Some(description) = content.describe_state(state) else {
        return false;
    };
    let id = description.split('[').next().unwrap_or_default();
    id == "minecraft:lever"
        || (id.starts_with("minecraft:")
            && id.ends_with("_button")
            && tags::require().is_ok_and(|tags| tags.contains("block", "minecraft:buttons", id)))
}

fn usable_at(world: World<'_>, target: Target) -> bool {
    let Ok(content) = content::require() else {
        return false;
    };
    let mut state = [content::UNLOADED_STATE];
    world.read(&[target.pos()], &mut state) && usable(content, state[0])
}

fn distance_squared(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum()
}

fn reachable(position: [f64; 3], target: Target) -> bool {
    distance_squared(position, target.corner().map(|n| n + 0.5)) <= 22.0
}

// The released loop is y=-2..1, x=-3..2, then z=-3..2, with exclusive upper bounds.
fn candidates(center: Pos) -> [Pos; 144] {
    std::array::from_fn(|i| Pos {
        x: center.x.saturating_add((i % 36 / 6) as i32 - 3),
        y: center.y.saturating_add((i / 36) as i32 - 2),
        z: center.z.saturating_add((i % 6) as i32 - 3),
    })
}

fn select_target(world: World<'_>, mob: Entity<'_>) -> Option<Target> {
    let position = mob.view()?.position;
    let [x, y, z] = position.map(|n| n.floor() as i32);
    let center = Pos { x, y, z };
    // The released synced target initially points at the conductor's own block.
    let previous = saved_target(mob);
    let target = previous.unwrap_or(center.into());
    if reachable(position, target) && usable_at(world, target) {
        return (previous.is_some() || save_target(mob, target)).then_some(target);
    }
    let eye = eye(mob)?;
    let content = content::require().ok()?;
    let positions = candidates(center);
    let mut states = [content::UNLOADED_STATE; 144];
    if !world.read(&positions, &mut states) {
        return None;
    }
    for (pos, state) in positions.into_iter().zip(states) {
        let target = Target::from(pos);
        // Java compares BlockHitResult.getBlockPos(), even for a miss whose
        // endpoint is the target corner. A hit on a different block occludes it.
        if usable(content, state)
            && world
                .outline(eye, target.corner())
                .is_some_and(|hit| hit.block == pos)
        {
            return save_target(mob, target).then_some(target);
        }
    }
    None
}

fn looking_toward(from: [f64; 3], to: [f64; 3], yaw: f32, pitch: f32) -> bool {
    let delta: [f64; 3] = std::array::from_fn(|i| to[i] - from[i]);
    let length = delta.iter().map(|n| n * n).sum::<f64>().sqrt();
    if !length.is_finite() || length == 0.0 {
        return false;
    }
    let (sin_yaw, cos_yaw) = f64::from(yaw).to_radians().sin_cos();
    let (sin_pitch, cos_pitch) = f64::from(pitch).to_radians().sin_cos();
    let forward = [-sin_yaw * cos_pitch, -sin_pitch, cos_yaw * cos_pitch];
    let dot = forward
        .into_iter()
        .zip(delta)
        .map(|(a, b)| a * b)
        .sum::<f64>()
        / length;
    dot > 1.0 - 0.017
}

fn gaze(world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(entities), Ok(ai), Ok(mobs), Ok(equipment), Some(mob_view), Some(mob_eye)) = (
        entities::require(),
        mob_ai::require(),
        mobs::require(),
        equipment::require(),
        mob.view(),
        eye(mob),
    ) else {
        return false;
    };
    // Only ordinary one-player operator admission is defined here. Multiple
    // players, possession, and other head equipment predicates remain separate.
    let players = entities.players(world);
    let [id] = players.as_slice() else {
        return false;
    };
    entities
        .with_entity(world, *id, |player| {
            let (Some(view), Some(player_eye), Some(armor)) =
                (player.view(), eye(player), equipment.living_armor(player))
            else {
                return false;
            };
            let head = &armor[0];
            let valid_head = head == "minecraft:air"
                || usize::try_from(load(mob).color)
                    .ok()
                    .and_then(|index| super::super::caps::COLORS.get(index))
                    .is_some_and(|(color, _)| {
                        head.strip_prefix("railways:")
                            .and_then(|id| id.strip_suffix("_conductor_cap"))
                            == Some(*color)
                    });
            mobs.game_mode(player) == Some(0)
                && valid_head
                && distance_squared(mob_view.position, view.position) < 256.0
                && looking_toward(player_eye, mob_eye, view.yaw, view.pitch)
                && ai.eye_visibility(player, mob)
        })
        .unwrap_or(false)
}

fn activate(world: World<'_>, mob: Entity<'_>) -> Option<()> {
    let target = saved_target(mob)?;
    let view = mob.view()?;
    let eye = eye(mob)?;
    if !reachable(view.position, target) || !usable_at(world, target) {
        return None;
    }
    let hit = world.outline(eye, target.corner())?;
    if hit.block != target.pos() {
        return None;
    }
    let corner = target.corner();
    let cursor = std::array::from_fn(|i| (hit.location.0[i] - corner[i]) as f32);
    let mut actor = connectionless_player::require()
        .ok()?
        .create(world, PROFILE, "[Conductor]")?;
    let result = actor.perform(
        world,
        Pose {
            position: eye,
            yaw: view.yaw,
            pitch: view.pitch,
        },
        &[],
        Action::UseBlock {
            position: hit.block,
            face: hit.face,
            cursor,
        },
    )?;
    // Ordinary vanilla controls intrinsically return no inventory or XP.
    // If native callbacks nevertheless produce outputs, release them at the
    // actual conductor as with its other loose returns. The detached API does
    // not expose downstream origin coordinates, so this is not origin parity.
    let stacks = stacks::require().ok()?;
    for stack in std::iter::once(&result.hand)
        .chain(&result.overflow)
        .filter(|stack| !stack.is_empty())
    {
        let _ = stacks.spawn(world, view.position, [0.0, 0.1, 0.0], stack);
    }
    let mobs = mobs::require().ok()?;
    let mut experience = result.experience;
    while experience != 0 {
        let amount = experience.min(u64::from(u32::MAX)) as u32;
        let _ = mobs.award_experience(world, view.position, amount);
        experience -= u64::from(amount);
    }
    (result.outcome == connectionless_player::Outcome::Applied).then_some(())
}

fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let Some(state) = mobs::require().ok().and_then(|mobs| mobs.state(mob)) else {
        return false;
    };
    // An unset native conductor uses the released default role, but a malformed
    // saved role is not authority to operate real redstone.
    let default_job = state.is_empty()
        || fastnbt::from_bytes::<super::State>(&state)
            .is_ok_and(|state| state.job == Job::RedstoneOperator);
    if !default_job || mob.vehicle().is_some() {
        return false;
    }
    match (key, phase) {
        (PONDER, goal_phase::CAN_START | goal_phase::CONTINUE) => {
            select_target(world, mob).is_some()
        }
        (PONDER, goal_phase::TICK) => saved_target(mob).is_some_and(|target| {
            mob_ai::require().is_ok_and(|ai| ai.look_at(mob, target.corner()))
        }),
        (LOOKED_AT, goal_phase::CAN_START | goal_phase::CONTINUE) => gaze(world, mob),
        // Exactly one native use on goal start; sustained gaze only continues.
        (LOOKED_AT, goal_phase::START) => activate(world, mob).is_some(),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_search_order_and_reach() {
        let center = Pos {
            x: 10,
            y: 20,
            z: 30,
        };
        let positions = candidates(center);
        assert_eq!(positions[0], Pos { x: 7, y: 18, z: 27 });
        assert_eq!(positions[5], Pos { x: 7, y: 18, z: 32 });
        assert_eq!(positions[6], Pos { x: 8, y: 18, z: 27 });
        assert_eq!(positions[36], Pos { x: 7, y: 19, z: 27 });
        assert_eq!(
            positions[143],
            Pos {
                x: 12,
                y: 21,
                z: 32
            }
        );
        assert!(reachable([10.5, 20.0, 30.5], center.into()));
        assert!(!reachable([10.5, 20.0, 35.5], center.into()));
    }

    #[test]
    fn genuine_eye_direction_and_threshold() {
        let origin = [0.0, 0.0, 0.0];
        assert!(looking_toward(origin, [0.0, 0.0, 2.0], 0.0, 0.0));
        assert!(looking_toward(origin, [0.0, 0.0, 2.0], 9.0, 0.0));
        assert!(!looking_toward(origin, [0.0, 0.0, 2.0], 12.0, 0.0));
        assert!(!looking_toward(origin, [0.0, 0.0, 2.0], 180.0, 0.0));
        assert!(looking_toward(origin, [0.0, -1.0, 1.0], 0.0, 45.0));
        assert!(!looking_toward(origin, origin, 0.0, 0.0));
    }

    #[test]
    fn target_uses_saved_coordinate_compound() {
        let pos = Pos {
            x: -8,
            y: 151,
            z: 6,
        };
        let bytes = fastnbt::to_bytes(&Target::from(pos)).unwrap();
        let restored: Target = fastnbt::from_bytes(&bytes).unwrap();
        assert_eq!(restored.pos(), pos);
    }
}
