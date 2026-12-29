//! The Deployer's timed native player actions and transport processing.
use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    connectionless_player::{self, Action, Actor, ConnectionlessPlayers, Outcome, Outputs, Pose},
    content::{Block, CollisionBox, Content, Placement, State, World},
    effects::SOUND_BLOCKS,
    interaction::{BlockUseResult, UseBlock},
    items::Item,
    stacks::{self, ItemDisplay, ItemDisplayAlternative, ItemDisplayAlternatives},
};
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

use crate::{
    DIRECTIONS, ENTITIES, ITEMS, Kinetics, STACKS, StateIds, TAGS, WRENCH,
    belt_inventory::{TransportedItemStack, count, with_count},
    display_model::ModelDisplay,
    kinetics::{FACES, Kind, directional_shaft_axis, face_axis, positive},
    manual_application, offset,
    processing_recipes::{self, Deployment, ProcessingResult, item_id},
};

pub const ID: &str = "create:deployer";
const EXTEND: i32 = 1000;
const RETRACT: i32 = 1000;
const COOLDOWN: i32 = 500;
const MAX_REACH: f32 = 1.25;
const MAX_HAND_OFFSET: f32 = 21.0 / 16.0;
const POLE_MODEL: &str = "create:moddedmc/parts/deployer/pole";
const POINTING_MODEL: &str = "create:moddedmc/parts/deployer/pointing";
const THIRD_PERSON_RIGHT_HAND: u8 = 2;
const FIXED_ITEM: u8 = 8;
const HOLDING_MODEL: &str = "create:moddedmc/parts/deployer/holding";
const PUNCHING_MODEL: &str = "create:moddedmc/parts/deployer/punching";
const ACTION_START: f64 = 1.515625;
const ACTION_END: f64 = 2.484375;
const DESTROY_TICKS: u32 = 16;
const CUSTOM_TOOL_POSE: &str =
    "create_central_kitchen:render_deployer_using_item_with_custom_transform";
static ITEM_DISPLAY_ALTERNATIVES: OnceLock<ItemDisplayAlternatives> = OnceLock::new();
static PLAYERS: OnceLock<ConnectionlessPlayers> = OnceLock::new();

pub(crate) fn require() -> Result<(), moddedmc_api::InterfaceUnavailable> {
    let _ = PLAYERS.set(connectionless_player::require()?);
    Ok(())
}

pub(crate) fn start_display_alternatives() {
    if let Ok(api) = stacks::require_item_display_alternatives() {
        let _ = ITEM_DISPLAY_ALTERNATIVES.set(api);
    }
}

fn variants() -> impl Iterator<Item = (u8, bool, String)> {
    [true, false].into_iter().flat_map(|along_first| {
        (0..6).map(move |facing| (facing, along_first, properties(facing, along_first)))
    })
}

fn properties(facing: u8, along_first: bool) -> String {
    format!(
        "axis_along_first={along_first},facing={}",
        DIRECTIONS[usize::from(facing)]
    )
}

pub fn register(content: Content, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let rows: Vec<_> = variants()
        .map(|(facing, along_first, properties)| {
            let (x, y) =
                [(270, 0), (90, 0), (0, 180), (0, 0), (0, 90), (0, 270)][usize::from(facing)];
            let y = y + if facing < 2 && !along_first { 90 } else { 0 };
            let shaft_axis = directional_shaft_axis(facing, along_first);
            let model = if facing >= 2 && shaft_axis == 1 {
                "create:block/deployer/vertical"
            } else {
                "create:block/deployer/horizontal"
            };
            let shape = [crate::piston::axial_box(facing, 0, 12, 0, 16)];
            (properties, x, y, shaft_axis, model, shape)
        })
        .collect();
    let states: Vec<_> = rows
        .iter()
        .map(|(properties, x, y, axis, model, shape)| State {
            properties,
            physical: "minecraft:stone",
            model,
            rotating_model: "create:block/shaft",
            x: *x,
            y: *y,
            orientation: crate::relay_orientation(*axis),
            shape,
        })
        .collect();
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Deployer",
            item_model: "create:item/deployer",
            entity: ID,
            states: &states,
        },
        Some(crate::placed_state),
    )?;
    // DeployerBlock.getShape uses CASING_12PX plus SIX_VOXEL_POLE,
    // while getCollisionShape uses only CASING_12PX. The exposed pole
    // is the front region that switches modes when clicked with a wrench.
    for (facing, _, properties) in variants() {
        let collision = interaction_box(facing, 12, 0, 16);
        let pole = interaction_box(facing, 16, 5, 11);
        content.set_state_shapes(
            registry,
            &format!("{ID}[{properties}]"),
            &[collision],
            &[collision, pole],
            None,
        )?;
    }
    let items = ITEMS.get().ok_or(RegistrationError::InvalidDefinition)?;
    for (id, name, model) in [
        ("create:brass_hand", "Brass Hand", "create:item/brass_hand"),
        (
            "create:precision_mechanism",
            "Precision Mechanism",
            "create:item/precision_mechanism",
        ),
        (
            "create:incomplete_precision_mechanism",
            "Incomplete Precision Mechanism",
            "create:item/incomplete_precision_mechanism",
        ),
        (
            "create:incomplete_track",
            "Incomplete Track",
            "create:item/incomplete_track",
        ),
    ] {
        items.add_item(
            registry,
            &Item {
                id,
                display_name: name,
                carrier: "minecraft:paper",
                model,
            },
        )?;
    }
    Ok(())
}

fn interaction_box(facing: u8, length: i16, min: i16, max: i16) -> CollisionBox {
    let shape = crate::piston::axial_box(facing, 0, length, min, max);
    CollisionBox {
        min: shape.min.map(|pixel| f64::from(pixel) / 16.0),
        max: shape.max.map(|pixel| f64::from(pixel) / 16.0),
    }
}

pub fn add_states(content: Content, states: &mut StateIds) {
    for (facing, along_first, selector) in variants() {
        states.add(
            content,
            ID,
            &selector,
            Some(Kind::Deployer {
                facing,
                along_first,
            }),
        );
    }
}

pub fn placed(
    args: &Placement<'_>,
    look: u8,
    states: &StateIds,
    neighbors: &[u32; 7],
) -> Option<u32> {
    let (facing, along_first) = placement_axis(args, look, states, neighbors);
    states.lookup(&format!("{ID}[{}]", properties(facing, along_first)))
}

pub(crate) fn placement_axis(
    args: &Placement<'_>,
    look: u8,
    states: &StateIds,
    neighbors: &[u32; 7],
) -> (u8, bool) {
    let facing = look ^ u8::from(!args.sneak);
    let horizontal_is_x = face_axis(crate::nearest_looking_direction(args.yaw, 0.0)) == 0;
    (
        facing,
        shaft_alignment(facing, horizontal_is_x, states, neighbors),
    )
}

pub(crate) fn shaft_alignment(
    facing: u8,
    default_along_first: bool,
    states: &StateIds,
    neighbors: &[u32; 7],
) -> bool {
    let shaft_towards = |side: u8| {
        states
            .kind(neighbors[usize::from(side)])
            .is_some_and(|kind| kind.has_shaft_towards(side ^ 1))
    };
    if facing < 2 {
        let x = shaft_towards(4) || shaft_towards(5);
        let z = shaft_towards(2) || shaft_towards(3);
        if x == z { default_along_first } else { x }
    } else {
        (face_axis(facing) == 2) ^ (shaft_towards(0) || shaft_towards(1))
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "UPPERCASE")]
enum Phase {
    #[default]
    Waiting,
    Expanding,
    Retracting,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "UPPERCASE")]
enum Mode {
    #[default]
    Use,
    Punch,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Deployer {
    #[serde(rename = "State")]
    phase: Phase,
    timer: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    reach: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub held_item: Option<Value>,
    mode: Mode,
    #[serde(rename = "Overflow", skip_serializing_if = "Vec::is_empty")]
    pub overflow: Vec<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    actor_identity: Option<[i32; 4]>,
    #[serde(skip)]
    pub(crate) busy: bool,
}

impl Deployer {
    fn consume_held(&mut self) {
        if let Some(held) = &self.held_item {
            let remaining = count(held) - 1;
            self.held_item = (remaining > 0).then(|| with_count(held, remaining));
        }
    }
}

fn start(deployer: &mut Deployer, world: World<'_>, target: Pos, facing: u8) {
    deployer.phase = Phase::Expanding;
    deployer.timer = EXTEND;
    let axis = usize::from(face_axis(facing));
    // Sample along the center of the target block, matching the Deployer's axial reach ray.
    let nearest = world
        .collision_shape(target)
        .into_iter()
        .flatten()
        .filter(|shape| {
            (0..3)
                .filter(|&i| i != axis)
                .all(|i| (shape.min[i]..=shape.max[i]).contains(&0.5))
        })
        .map(|shape| {
            if positive(facing) {
                shape.min[axis]
            } else {
                1.0 - shape.max[axis]
            }
        })
        .fold(0.75, f64::min);
    deployer.reach = Some(0.5 + nearest.clamp(0.0, 0.75) as f32);
}

#[derive(Clone, Copy, PartialEq)]
struct HandPose {
    facing: u8,
    along_first: bool,
    holding: bool,
    punching: bool,
    distance: f32,
}

impl Deployer {
    fn hand_pose(&self, facing: u8, along_first: bool) -> HandPose {
        let progress = match self.phase {
            Phase::Waiting => 0.0,
            Phase::Expanding => 1.0 - self.timer as f32 / EXTEND as f32,
            Phase::Retracting => self.timer as f32 / RETRACT as f32,
        }
        .clamp(0.0, 1.0);
        let holding = self.held_item.is_some();
        let hand_length = if holding { 4.0 / 16.0 } else { 0.0 };
        let distance =
            (progress * (self.reach.unwrap_or(MAX_REACH) + hand_length)).min(MAX_HAND_OFFSET);
        HandPose {
            facing,
            along_first,
            holding,
            punching: self.mode == Mode::Punch,
            distance,
        }
    }
}

#[derive(Default)]
pub(crate) struct HandDisplays {
    hand: ModelDisplay,
    pole: ModelDisplay,
    item: ModelDisplay,
    held: Option<Value>,
    alternate_item: Option<(u8, bool, Vec<u8>)>,
    pose: Option<HandPose>,
}

impl HandDisplays {
    fn show(&mut self, world: World<'_>, pos: Pos, pose: HandPose, held: Option<Value>) {
        if self.held != held {
            self.item.clear(world);
            self.held = held;
            self.alternate_item = None;
        }
        let facing = usize::from(pose.facing);
        let [x, y] = [
            [90.0f32, 0.0],
            [270.0, 0.0],
            [0.0, 180.0],
            [0.0, 0.0],
            [0.0, 270.0],
            [0.0, 90.0],
        ][facing];
        let (sx, cx) = (x.to_radians() * 0.5).sin_cos();
        let (sy, cy) = (y.to_radians() * 0.5).sin_cos();
        let [x, y, z, w] = [sx * cy, cx * sy, -sx * sy, cx * cy];
        let position = [pos.x, pos.y, pos.z].map(f64::from);
        let mut display = ItemDisplay {
            position: std::array::from_fn(|i| {
                position[i] + 0.5 + f64::from(FACES[facing][i]) * f64::from(pose.distance)
            }),
            rotation: [x, y, z, w],
            scale: 1.0,
            context: 0,
            interpolation: 1,
        };
        let hand_model = if pose.punching {
            PUNCHING_MODEL
        } else if pose.holding {
            HOLDING_MODEL
        } else {
            POINTING_MODEL
        };
        self.hand.show_exterior(world, hand_model, &display);
        if pose.along_first ^ (face_axis(pose.facing) == 2) {
            let half = std::f32::consts::FRAC_1_SQRT_2;
            display.rotation = [
                (x + y) * half,
                (y - x) * half,
                (z + w) * half,
                (w - z) * half,
            ];
        }
        self.pole.show_exterior(world, POLE_MODEL, &display);
        self.show_item(world, position, pose);
        self.pose = Some(pose);
    }

    fn show_item(&mut self, world: World<'_>, center: [f64; 3], pose: HandPose) {
        let Some(held) = &self.held else { return };
        let (Some(id), Ok(stack)) = (item_id(held), fastnbt::to_bytes(held)) else {
            return;
        };
        let handheld = TAGS
            .get()
            .is_some_and(|tags| tags.contains("item", "create:handheld_in_deployer_use", id));
        let block = STACKS
            .get()
            .and_then(|stacks| stacks.info(&stack))
            .is_some_and(|info| info.block);
        let display = held_item_pose(center, pose, handheld, block);
        if let Some(api) = ITEM_DISPLAY_ALTERNATIVES.get().filter(|_| handheld) {
            if self
                .alternate_item
                .as_ref()
                .is_none_or(|(facing, was_block, _)| *facing != pose.facing || *was_block != block)
            {
                let ordinary = held_item_pose(center, pose, false, block);
                let alternative = ItemDisplayAlternative {
                    translation: std::array::from_fn(|i| {
                        (ordinary.position[i] - display.position[i]) as f32
                    }),
                    rotation: ordinary.rotation,
                    scale: ordinary.scale,
                    context: ordinary.context,
                };
                let decorated = api
                    .decorate(&stack, CUSTOM_TOOL_POSE, &alternative)
                    .unwrap_or_else(|| stack.clone());
                // ModelDisplay caches the stack by item id.
                self.item.clear(world);
                self.alternate_item = Some((pose.facing, block, decorated));
            }
        } else if self.alternate_item.take().is_some() {
            self.item.clear(world);
        }
        let visual_stack = self
            .alternate_item
            .as_ref()
            .map_or(&stack, |(_, _, bytes)| bytes);
        self.item.show_stack(world, id, visual_stack, &display);
    }

    pub(crate) fn clear(&mut self, world: World<'_>) {
        self.hand.clear(world);
        self.pole.clear(world);
        self.item.clear(world);
    }
}

fn held_item_pose(origin: [f64; 3], pose: HandPose, handheld: bool, block: bool) -> ItemDisplay {
    let facing = usize::from(pose.facing);
    let [pitch, yaw] = [
        [-90.0_f32, 0.0],
        [90.0, 0.0],
        [0.0, 0.0],
        [0.0, 180.0],
        [0.0, 90.0],
        [0.0, 270.0],
    ][facing];
    let mut position = std::array::from_fn(|i| {
        origin[i] + 0.5 + f64::from(FACES[facing][i]) * f64::from(pose.distance + 11. / 16.)
    });
    if handheld {
        // Central Kitchen translates downward in the hand's local frame before tilting.
        let down = match pose.facing {
            0 => [0.0, 0.0, 1.0],
            1 => [0.0, 0.0, -1.0],
            _ => [0.0, -1.0, 0.0],
        };
        for (coordinate, direction) in position.iter_mut().zip(down) {
            *coordinate += direction / 8.0;
        }
    }
    let pitch = if handheld { pitch - 22.5 } else { pitch };
    let (sx, cx) = (pitch.to_radians() * 0.5).sin_cos();
    let (sy, cy) = (yaw.to_radians() * 0.5).sin_cos();
    ItemDisplay {
        position,
        rotation: [sx * cy, cx * sy, -sx * sy, cx * cy],
        scale: if handheld {
            0.75
        } else if block {
            0.734_375
        } else {
            0.5
        },
        context: if handheld {
            THIRD_PERSON_RIGHT_HAND
        } else {
            FIXED_ITEM
        },
        interpolation: 1,
    }
}

pub(crate) struct NativeAction {
    pos: Pos,
    serial: u64,
    facing: u8,
    mode: Mode,
    identity: [u8; 16],
    held: Option<Value>,
    actor: Option<Actor>,
}

fn target_at(pos: Pos, facing: u8) -> Pos {
    offset(pos, FACES[usize::from(facing)].map(|step| step * 2))
}

fn should_activate(world: World<'_>, target: Pos, held: Option<&Value>) -> bool {
    let mut state = [moddedmc_api::abi::UNLOADED_STATE];
    if !world.read(&[target], &mut state) || state[0] == moddedmc_api::abi::UNLOADED_STATE {
        return false;
    }
    let Some(item) = held.and_then(item_id) else {
        return true;
    };
    if crate::CONTENT
        .get()
        .and_then(|content| content.block_item(state[0]))
        .as_deref()
        == Some(item)
    {
        return false;
    }
    if let Some(fluid) = item.strip_suffix("_bucket")
        && world.fluid_id(target).as_deref() == Some(fluid)
    {
        return false;
    }
    true
}

pub(crate) fn change_mode(kinetics: &mut Kinetics, pos: Pos) -> bool {
    let Some(be) = kinetics.get_mut(pos) else {
        return false;
    };
    let Some(deployer) = be.deployer.as_mut().filter(|deployer| !deployer.busy) else {
        return false;
    };
    deployer.mode = if deployer.mode == Mode::Use {
        Mode::Punch
    } else {
        Mode::Use
    };
    be.dirty = true;
    kinetics.deployer_actors.remove(&pos);
    true
}

fn pose(pos: Pos, facing: u8, distance: f64) -> [f64; 3] {
    let origin = [pos.x, pos.y, pos.z];
    std::array::from_fn(|axis| {
        f64::from(origin[axis]) + 0.5 + f64::from(FACES[usize::from(facing)][axis]) * distance
    })
}

// Piston-ignored is not a display-only classification: ordinary area effect
// clouds and ominous item spawners are ignored by pistons as well.
fn deployer_target_allowed(flags: u32, registry_id: impl FnOnce() -> &'static str) -> bool {
    flags & moddedmc_api::abi::ENTITY_ALIVE != 0
        && !matches!(
            registry_id(),
            "minecraft:item"
                | "minecraft:experience_orb"
                | "minecraft:item_display"
                | "minecraft:block_display"
                | "minecraft:text_display"
                | "minecraft:interaction"
                | "minecraft:marker"
        )
}

fn target_entity(world: World<'_>, target: Pos) -> Option<i32> {
    let entities = *ENTITIES.get()?;
    let min = [target.x, target.y, target.z].map(f64::from);
    let max = min.map(|value| value + 1.0);
    let targets: Vec<_> = entities
        .entities_in(world, min, max, -1)
        .into_iter()
        .filter(|&id| {
            entities
                .with_entity(world, id, |entity| {
                    deployer_target_allowed(entity.flags(), || entity.registry_id())
                })
                .unwrap_or(false)
        })
        .collect();
    if targets.is_empty() {
        None
    } else {
        targets
            .get(crate::belt_inventory::next_int(targets.len() as u32) as usize)
            .copied()
    }
}

fn invoke(
    actor: &mut Actor,
    world: World<'_>,
    pose: Pose,
    result: &mut Outputs,
    action: Action,
) -> bool {
    let Some(next) = actor.perform(world, pose, &result.hand, action) else {
        return false;
    };
    result.outcome = next.outcome;
    result.hand = next.hand;
    result.overflow.extend(next.overflow);
    result.experience = result.experience.saturating_add(next.experience);
    true
}

fn activate_native(world: World<'_>, pending: &NativeAction, actor: &mut Actor) -> Option<Outputs> {
    let target = target_at(pending.pos, pending.facing);
    let start = pose(pending.pos, pending.facing, ACTION_START);
    let end = pose(pending.pos, pending.facing, ACTION_END);
    let yaw = [0.0, 0.0, 180.0, 0.0, 90.0, 270.0][usize::from(pending.facing)];
    let pitch = match pending.facing {
        0 => 90.0,
        1 => -90.0,
        _ => 0.0,
    };
    let pose = Pose {
        position: start,
        yaw,
        pitch,
    };
    let mut result = Outputs {
        outcome: Outcome::Pass,
        hand: pending
            .held
            .as_ref()
            .map(fastnbt::to_bytes)
            .transpose()
            .ok()?
            .unwrap_or_default(),
        overflow: Vec::new(),
        experience: 0,
    };
    if let Some(entity) = target_entity(world, target) {
        let action = if pending.mode == Mode::Punch {
            Action::Attack(entity)
        } else {
            Action::Interact(entity)
        };
        if !invoke(actor, world, pose, &mut result, action) {
            return None;
        }
        if pending.mode == Mode::Punch || result.outcome != Outcome::Pass {
            return Some(result);
        }
    }
    let Some(hit) = world.outline(start, end) else {
        return Some(result);
    };
    let face = if hit.hit {
        hit.face
    } else {
        pending.facing ^ 1
    };
    let target_coords = [target.x, target.y, target.z];
    let cursor = std::array::from_fn(|axis| {
        (hit.location.0[axis] - f64::from(target_coords[axis])).clamp(0.0, 1.0) as f32
    });
    if pending.mode == Mode::Punch {
        let action = Action::PunchBlock {
            position: target,
            face,
            ticks: if result.hand.is_empty() {
                0
            } else {
                DESTROY_TICKS
            },
        };
        invoke(actor, world, pose, &mut result, action);
    } else if invoke(
        actor,
        world,
        pose,
        &mut result,
        Action::UseBlock {
            position: target,
            face,
            cursor,
        },
    ) && result.outcome == Outcome::Pass
        && !result.hand.is_empty()
        && pending.held.as_ref().and_then(item_id).is_none_or(|id| {
            id != "minecraft:ender_pearl"
                && !TAGS
                    .get()
                    .is_some_and(|tags| tags.contains("item", "create:deployable_drink", id))
        })
    {
        invoke(actor, world, pose, &mut result, Action::UseItem);
    }
    Some(result)
}

fn add_stack(deployer: &mut Deployer, mut stack: Value) {
    let max = fastnbt::to_bytes(&stack)
        .ok()
        .and_then(|bytes| STACKS.get()?.info(&bytes))
        .map_or(64, |info| info.max_count as i32);
    if deployer.held_item.is_none() {
        deployer.held_item = Some(stack);
        return;
    }
    for existing in deployer
        .held_item
        .iter_mut()
        .chain(deployer.overflow.iter_mut())
    {
        if with_count(existing, 1) != with_count(&stack, 1) {
            continue;
        }
        let accepted = count(&stack).min((max - count(existing)).max(0));
        if accepted > 0 {
            *existing = with_count(existing, count(existing) + accepted);
            stack = with_count(&stack, count(&stack) - accepted);
            if count(&stack) == 0 {
                return;
            }
        }
    }
    deployer.overflow.push(stack);
}

pub(crate) fn run_actions(world: World<'_>, actions: Vec<NativeAction>) {
    for mut pending in actions {
        let mut actor = pending
            .actor
            .take()
            .or_else(|| PLAYERS.get()?.create(world, pending.identity, "Deployer"));
        let result = actor
            .as_mut()
            .and_then(|actor| activate_native(world, &pending, actor));
        let mut held = pending.held.take();
        let mut overflow = Vec::new();
        let mut activated = false;
        if let Some(result) = result {
            held = if result.hand.is_empty() {
                None
            } else {
                fastnbt::from_bytes(&result.hand).ok()
            };
            overflow = result
                .overflow
                .iter()
                .filter_map(|bytes| fastnbt::from_bytes(bytes).ok())
                .collect();
            activated = true;
            // Create 6.0.10 suppresses the Deployer's experience drops. The
            // generic actor reports them for an opt-in consumer such as CEI.
        }
        let undelivered = crate::with_world(world, |kinetics| {
            let Some(be) = kinetics
                .get_mut(pending.pos)
                .filter(|be| be.serial == pending.serial)
            else {
                return Some((held, overflow));
            };
            let Some(deployer) = be.deployer.as_mut() else {
                return Some((held, overflow));
            };
            deployer.held_item = held;
            for stack in overflow {
                add_stack(deployer, stack);
            }
            deployer.busy = false;
            if activated && let Some(owner) = &mut be.advancement_owner {
                owner.award(world, "create:deployer");
            }
            be.dirty = true;
            if let Some(actor) = actor {
                kinetics.deployer_actors.insert(pending.pos, actor);
            }
            crate::flush(world, kinetics);
            None
        });
        if let Some((held, overflow)) = undelivered
            && let Some(stacks) = STACKS.get()
        {
            let position = pose(pending.pos, pending.facing, 0.0);
            for stack in held.into_iter().chain(overflow) {
                if let Ok(bytes) = fastnbt::to_bytes(&stack) {
                    stacks.spawn(world, position, [0.0; 3], &bytes);
                }
            }
        }
    }
}

pub fn tick(world: World<'_>, time: u64, kinetics: &mut Kinetics) -> Vec<NativeAction> {
    let mut actions = Vec::new();
    for (pos, item) in kinetics.dropped_deployers.drain(..) {
        if let (Some(&stacks), Ok(bytes)) = (STACKS.get(), fastnbt::to_bytes(&item)) {
            stacks.spawn(
                world,
                [pos.x, pos.y, pos.z].map(|c| f64::from(c) + 0.5),
                [0.0; 3],
                &bytes,
            );
        }
    }
    if !kinetics.has_kind(crate::kinetics::KindBucket::Deployer) {
        return actions;
    }
    let positions = kinetics.take_positions_of(crate::kinetics::KindBucket::Deployer);
    let recipes = processing_recipes::current();
    kinetics.recipes.clone_from(&recipes);
    for &pos in &positions {
        let Some(Kind::Deployer { facing, .. }) = kinetics.kind(pos) else {
            continue;
        };
        let target = target_at(pos, facing);
        let has_transport = facing == 0
            && (kinetics.depots.contains_key(&target)
                || matches!(kinetics.kind(target), Some(Kind::Belt(_))));
        let Some(be) = kinetics.get_mut(pos) else {
            continue;
        };
        let speed = be.get_speed().abs();
        let Some(deployer) = be.deployer.as_mut() else {
            continue;
        };
        if speed == 0.0 || deployer.busy {
            continue;
        }
        if deployer.timer > 0 {
            let timer_speed = (speed * 2.0).clamp(8.0, 512.0) as i32;
            deployer.timer = (deployer.timer - timer_speed).max(0);
        } else {
            let application = || {
                if has_transport || deployer.mode != Mode::Use {
                    return None;
                }
                let ingredient = deployer.held_item.as_ref().and_then(item_id)?;
                manual_application::recipe_at(world, target, recipes.as_deref()?, ingredient)
            };
            match deployer.phase {
                Phase::Waiting => {
                    if world.has_neighbor_signal(pos)
                        || !deployer.overflow.is_empty()
                        || (has_transport && application().is_none())
                        || (deployer.mode == Mode::Use
                            && application().is_none()
                            && !should_activate(world, target, deployer.held_item.as_ref()))
                    {
                        continue;
                    }
                    start(deployer, world, target, facing);
                }
                Phase::Expanding => {
                    if let Some(recipe) = application()
                        && manual_application::apply(world, target, recipe)
                    {
                        if !recipe.keep_held_item {
                            deployer.consume_held();
                        }
                        if let Some(owner) = &mut be.advancement_owner {
                            owner.award(world, "create:deployer");
                            if recipe.result == "create:brass_casing" {
                                owner.award(world, "create:brass_casing");
                            }
                        }
                    } else if !has_transport {
                        let words = *deployer
                            .actor_identity
                            .get_or_insert_with(crate::logistics_stock::uuid);
                        let identity = std::array::from_fn(|i| words[i / 4].to_be_bytes()[i % 4]);
                        deployer.busy = true;
                        actions.push(NativeAction {
                            pos,
                            serial: be.serial,
                            facing,
                            mode: deployer.mode,
                            identity,
                            held: deployer.held_item.clone(),
                            actor: None,
                        });
                    }
                    deployer.phase = Phase::Retracting;
                    deployer.timer = RETRACT;
                }
                Phase::Retracting => {
                    deployer.phase = Phase::Waiting;
                    deployer.timer = COOLDOWN;
                }
            }
        }
        be.dirty = true;
    }
    for action in &mut actions {
        action.actor = kinetics.deployer_actors.remove(&action.pos);
    }
    for &pos in &positions {
        let pose = kinetics.get(pos).and_then(|be| {
            let Kind::Deployer {
                facing,
                along_first,
            } = be.kind
            else {
                return None;
            };
            let deployer = be.deployer.as_ref()?;
            let pose = deployer.hand_pose(facing, along_first);
            let previously_shown = kinetics.deployer_displays.get(&pos);
            if !time.is_multiple_of(20)
                && previously_shown.is_some_and(|visual| {
                    visual.pose == Some(pose) && visual.held == deployer.held_item
                })
            {
                return None;
            }
            Some((pose, deployer.held_item.clone()))
        });
        if let Some((pose, held)) = pose {
            kinetics
                .deployer_displays
                .entry(pos)
                .or_default()
                .show(world, pos, pose, held);
        }
    }
    kinetics.recycle_positions(positions);
    actions
}

pub fn process(
    world: World<'_>,
    kinetics: &mut Kinetics,
    pos: Pos,
    item: &TransportedItemStack,
) -> ProcessingResult {
    use ProcessingResult::{Convert, Hold, Pass};
    let Some(recipes) = kinetics.recipes.clone() else {
        return Pass;
    };
    let Some(be) = kinetics.get_mut(pos) else {
        return Pass;
    };
    if !matches!(be.kind, Kind::Deployer { facing: 0, .. }) || be.get_speed() == 0.0 {
        return Pass;
    }
    let Some(deployer) = be.deployer.as_mut() else {
        return Pass;
    };
    if deployer.mode != Mode::Use || deployer.busy || !deployer.overflow.is_empty() {
        return Pass;
    }
    if !item.locked && deployer.phase != Phase::Waiting {
        return Hold;
    }
    let powered = deployer.phase == Phase::Waiting && world.has_neighbor_signal(pos);
    if !item.locked && powered {
        return Pass;
    }
    let Some(held) = &deployer.held_item else {
        return Hold;
    };
    let Some(recipe) = recipes.deploy(&item.item, held) else {
        return Pass;
    };
    if deployer.phase == Phase::Waiting {
        if powered {
            return Pass;
        }
        start(deployer, world, offset(pos, [0, -2, 0]), 0);
        be.dirty = true;
        return Hold;
    }
    if !item.locked || deployer.phase != Phase::Retracting || deployer.timer != RETRACT {
        return Hold;
    }
    if matches!(recipe, Deployment::Polishing(_)) {
        let Some(replacement) = item_id(held)
            .filter(|id| crate::sandpaper::is_sandpaper(id))
            .and_then(|_| fastnbt::to_bytes(held).ok())
            .as_deref()
            .and_then(crate::sandpaper::wear)
        else {
            return Pass;
        };
        deployer.held_item = if replacement.is_empty() {
            None
        } else {
            let Ok(item) = fastnbt::from_bytes(&replacement) else {
                return Pass;
            };
            Some(item)
        };
        be.dirty = true;
        if let Some(effects) = crate::EFFECTS.get() {
            effects.play_sound(
                world,
                [pos.x, pos.y, pos.z].map(|coordinate| f64::from(coordinate) + 0.5),
                "create:sanding_short",
                SOUND_BLOCKS,
                0.25,
                1.0,
            );
        }
    } else {
        use processing_recipes::DeployerTool;
        match recipe.tool() {
            DeployerTool::Keep => (),
            DeployerTool::Consume => {
                deployer.consume_held();
                be.dirty = true;
            }
            DeployerTool::Wear => {
                let Some(damaged) = fastnbt::to_bytes(held)
                    .ok()
                    .and_then(|bytes| STACKS.get()?.damage(&bytes, 1))
                else {
                    return Pass;
                };
                deployer.held_item = if damaged.is_empty() {
                    None
                } else {
                    let Ok(remainder) = fastnbt::from_bytes(&damaged) else {
                        return Pass;
                    };
                    Some(remainder)
                };
                be.dirty = true;
            }
        }
    }
    let outputs = recipe.finish();
    if let Some(owner) = &mut be.advancement_owner {
        owner.award(world, "create:deployer");
        if outputs
            .iter()
            .any(|item| item_id(item) == Some("create:brass_casing"))
        {
            owner.award(world, "create:brass_casing");
        }
    }
    Convert {
        consumed: 1,
        outputs,
        lock_belt_outputs: false,
        hold_remainder: false,
    }
}

struct ManualSwapImage {
    previous: Option<Value>,
    replacement: Vec<u8>,
}

fn saved_deployer_image(deployer: &Deployer) -> Option<Value> {
    let bytes = fastnbt::to_bytes(deployer).ok()?;
    fastnbt::from_bytes(&bytes).ok()
}

fn manual_swap_image(
    bytes: &[u8],
    incoming: Option<&Value>,
    live: &Deployer,
) -> Option<ManualSwapImage> {
    let mut saved = fastnbt::from_bytes::<std::collections::HashMap<String, Value>>(bytes).ok()?;
    let raw = saved.get("Deployer")?;
    let decoded = fastnbt::from_bytes::<Deployer>(&fastnbt::to_bytes(raw).ok()?).ok()?;
    if decoded.phase != Phase::Waiting
        || live.busy
        || saved_deployer_image(&decoded).as_ref() != Some(raw)
        || saved_deployer_image(live).as_ref() != Some(raw)
    {
        return None;
    }
    let Value::Compound(mut fields) = raw.clone() else {
        return None;
    };
    if let Some(incoming) = incoming {
        fields.insert("HeldItem".into(), incoming.clone());
    } else {
        fields.remove("HeldItem");
    }
    saved.insert("Deployer".into(), Value::Compound(fields));
    Some(ManualSwapImage {
        previous: decoded.held_item,
        replacement: fastnbt::to_bytes(&saved).ok()?,
    })
}

fn canonical_swap_stack(item: &Value) -> Option<Vec<u8>> {
    use crate::manual_machine_pickup::{same_saved_stack, stack_shape};
    if !stack_shape(item) {
        return None;
    }
    let bytes = fastnbt::to_bytes(item).ok()?;
    let stacks = STACKS.get()?;
    let info = stacks.info(&bytes)?;
    if u32::try_from(count(item)).ok() != Some(info.count)
        || info.count == 0
        || info.count > info.max_count
    {
        return None;
    }
    let native = stacks.damage(&bytes, 0)?;
    same_saved_stack(item, &native).then_some(native)
}

/// The real staged default hand is available even when empty. Swap that exact
/// physical slot and the owned saved Deployer in the existing host journal.
fn swap_ordinary_hand(
    kinetics: &mut Kinetics,
    context: &UseBlock<'_>,
    facing: u8,
) -> BlockUseResult {
    let hand = context.stack.read().unwrap_or_default();
    let physical_count = context.stack.count();
    let incoming = if physical_count == 0 && hand.is_empty() {
        None
    } else {
        let Ok(item) = fastnbt::from_bytes::<Value>(&hand) else {
            return BlockUseResult::Consume;
        };
        if item_id(&item).is_some_and(|id| id == WRENCH || id == ID) {
            return BlockUseResult::Pass;
        }
        if u32::try_from(count(&item)).ok() != Some(physical_count)
            || physical_count == 0
            || canonical_swap_stack(&item).is_none()
        {
            return BlockUseResult::Consume;
        }
        Some(item)
    };
    let world = context.world;
    let pos = context.position;
    let Some(expected) = world.entity_snapshot(pos) else {
        return BlockUseResult::Consume;
    };
    if expected.state != context.state {
        return BlockUseResult::Consume;
    }
    // Do not synthesize an absent cache: an externally executing native
    // Deployer action may still own the earlier hand across an unload.
    let Some(be) = kinetics.get_mut(pos) else {
        return BlockUseResult::Consume;
    };
    if be.dirty
        || be.get_speed() != 0.0
        || !matches!(be.kind, Kind::Deployer { facing: active, .. } if active == facing)
    {
        return BlockUseResult::Consume;
    }
    let Some(live) = be.deployer.as_deref_mut() else {
        return BlockUseResult::Consume;
    };
    let Some(image) = manual_swap_image(&expected.nbt, incoming.as_ref(), live) else {
        return BlockUseResult::Consume;
    };
    let previous = match image.previous.as_ref() {
        Some(item) => {
            let Some(bytes) = canonical_swap_stack(item) else {
                return BlockUseResult::Consume;
            };
            bytes
        }
        None => Vec::new(),
    };
    if previous == hand {
        return BlockUseResult::Success;
    }
    if !context.compare_hand_block(&hand, &previous, &expected, &image.replacement) {
        return BlockUseResult::Consume;
    }
    live.held_item = incoming;
    BlockUseResult::Success
}

pub fn use_block(
    kinetics: &mut Kinetics,
    context: &mut UseBlock<'_>,
    facing: u8,
) -> BlockUseResult {
    let coordinate = context.hit[usize::from(face_axis(facing))];
    let end = if positive(facing) {
        coordinate
    } else {
        1.0 - coordinate
    };
    if end < 0.75 || context.player.is_none_or(|player| !player.may_build()) {
        return BlockUseResult::Pass;
    }
    if context.with_item
        && context.main_hand
        && !context.creative
        && !context.sneaking
        && context
            .player
            .is_some_and(|player| !player.is_simulated_player())
        && kinetics.get(context.position).is_some_and(|be| {
            be.get_speed() == 0.0
                && be
                    .deployer
                    .as_ref()
                    .is_some_and(|deployer| deployer.phase == Phase::Waiting)
        })
    {
        return swap_ordinary_hand(kinetics, context, facing);
    }
    let held = context.stack.read();
    if context.with_item && held.is_none() {
        return BlockUseResult::TryEmptyHand;
    }
    let incoming = held
        .as_deref()
        .and_then(|bytes| fastnbt::from_bytes::<Value>(bytes).ok());
    if held.is_some()
        && incoming
            .as_ref()
            .and_then(item_id)
            .is_none_or(|id| id == WRENCH || id == ID)
    {
        return BlockUseResult::Pass;
    }
    let Some(be) = kinetics.get_mut(context.position) else {
        return BlockUseResult::Fail;
    };
    let Some(deployer) = be.deployer.as_mut() else {
        return BlockUseResult::Fail;
    };
    if deployer.busy {
        return BlockUseResult::Fail;
    }
    let encoded = deployer
        .held_item
        .as_ref()
        .map(fastnbt::to_bytes)
        .transpose();
    let Ok(previous) = encoded else {
        return BlockUseResult::Fail;
    };
    let exchanged = if context.with_item {
        context.stack.write(previous.as_deref().unwrap_or_default())
    } else if let Some(bytes) = previous {
        context.give(&bytes)
    } else {
        false
    };
    if !exchanged {
        return BlockUseResult::Pass;
    }
    deployer.held_item = incoming;
    be.dirty = true;
    BlockUseResult::Success
}

/// The Deployer item handler has one held stack. Only identical stacks merge.
pub fn insert(
    kinetics: &mut Kinetics,
    pos: Pos,
    incoming: &TransportedItemStack,
    simulate: bool,
) -> Option<i32> {
    let be = kinetics.get_mut(pos)?;
    let deployer = be.deployer.as_mut()?;
    if deployer.busy {
        return Some(0);
    }
    let held = deployer.held_item.as_ref();
    if held.is_some_and(|held| with_count(held, 1) != with_count(&incoming.item, 1)) {
        return Some(0);
    }
    let stored = held.map_or(0, count);
    let accepted = count(&incoming.item).min((incoming.max_count() - stored).max(0));
    if !simulate && accepted > 0 {
        deployer.held_item = Some(with_count(&incoming.item, stored + accepted));
        be.dirty = true;
    }
    Some(accepted)
}

pub fn extract(kinetics: &mut Kinetics, pos: Pos, limit: i32, simulate: bool) -> Option<Value> {
    let be = kinetics.get_mut(pos)?;
    let deployer = be.deployer.as_mut()?;
    if deployer.busy {
        return None;
    }
    if let Some(item) = deployer.overflow.first_mut() {
        let extracted = count(item).min(limit);
        if extracted <= 0 {
            return None;
        }
        let stack = with_count(item, extracted);
        if !simulate {
            let remaining = count(item) - extracted;
            if remaining == 0 {
                deployer.overflow.remove(0);
            } else {
                *item = with_count(item, remaining);
            }
            be.dirty = true;
        }
        return Some(stack);
    }
    let item = deployer.held_item.as_ref()?;
    let extracted = count(item).min(limit);
    if extracted <= 0 {
        return None;
    }
    let stack = with_count(item, extracted);
    if !simulate {
        let remaining = count(item) - extracted;
        deployer.held_item = (remaining > 0).then(|| with_count(item, remaining));
        be.dirty = true;
    }
    Some(stack)
}

#[cfg(test)]
mod manual_swap_tests {
    use super::*;

    #[test]
    fn exact_manual_swap_changes_only_saved_held_item_and_refuses_stale_cache() {
        let old = fastnbt::nbt!({"id": "minecraft:iron_pickaxe", "count": 1_i32,
            "components":{"minecraft:custom_data":{"SwapPayer": 996_i32}}});
        let offered = fastnbt::nbt!({"id": "minecraft:golden_axe", "count": 1_i32,
            "components":{"minecraft:custom_data":{"SwapPayer": 997_i32}}});
        let mut live = Deployer {
            held_item: Some(old.clone()),
            ..Deployer::default()
        };
        let saved = std::collections::HashMap::from([
            ("Speed".to_owned(), Value::Float(0.0)),
            ("Deployer".to_owned(), saved_deployer_image(&live).unwrap()),
            ("Unrelated".to_owned(), Value::Int(23)),
        ]);
        let bytes = fastnbt::to_bytes(&saved).unwrap();
        let image = manual_swap_image(&bytes, Some(&offered), &live).unwrap();
        assert_eq!(image.previous, Some(old));
        let Value::Compound(mut expected) = saved["Deployer"].clone() else {
            panic!("test Deployer is a compound");
        };
        expected.insert("HeldItem".into(), offered.clone());
        let next =
            fastnbt::from_bytes::<std::collections::HashMap<String, Value>>(&image.replacement)
                .unwrap();
        assert_eq!(next.get("Speed"), saved.get("Speed"));
        assert_eq!(next.get("Unrelated"), saved.get("Unrelated"));
        assert_eq!(next.get("Deployer"), Some(&Value::Compound(expected)));
        live.busy = true;
        assert!(manual_swap_image(&bytes, Some(&offered), &live).is_none());
        live.busy = false;
        assert!(manual_swap_image(&image.replacement, None, &live).is_none());
        let reloaded =
            fastnbt::from_bytes::<Deployer>(&fastnbt::to_bytes(&next["Deployer"]).unwrap())
                .unwrap();
        let cold = manual_swap_image(&image.replacement, None, &reloaded).unwrap();
        assert_eq!(cold.previous, Some(offered));
        assert!(
            fastnbt::from_bytes::<std::collections::HashMap<String, Value>>(&cold.replacement)
                .unwrap()
                .get("Deployer")
                .is_some_and(|data| {
                    matches!(data, Value::Compound(fields) if !fields.contains_key("HeldItem"))
                })
        );
    }
}

#[cfg(test)]
mod target_tests {
    use super::deployer_target_allowed;
    use moddedmc_api::abi::{ENTITY_ALIVE, ENTITY_HANGING, ENTITY_IS_PLAYER, ENTITY_PUSH_IGNORED};

    #[test]
    fn deployer_retains_ordinary_targets_not_just_piston_pushable_ones() {
        for id in [
            "minecraft:area_effect_cloud",
            "minecraft:ominous_item_spawner",
        ] {
            assert!(deployer_target_allowed(
                ENTITY_ALIVE | ENTITY_PUSH_IGNORED,
                || id
            ));
        }
        assert!(deployer_target_allowed(
            ENTITY_ALIVE | ENTITY_HANGING,
            || { "minecraft:item_frame" }
        ));
        assert!(deployer_target_allowed(
            ENTITY_ALIVE | ENTITY_IS_PLAYER,
            || { "minecraft:player" }
        ));
        assert!(deployer_target_allowed(
            ENTITY_ALIVE,
            || "minecraft:armor_stand"
        ));
    }

    #[test]
    fn deployer_keeps_original_registry_and_alive_exclusions() {
        for id in ["minecraft:item", "minecraft:experience_orb"] {
            assert!(!deployer_target_allowed(ENTITY_ALIVE, || id));
        }
        for id in [
            "minecraft:item_display",
            "minecraft:block_display",
            "minecraft:text_display",
            "minecraft:interaction",
            "minecraft:marker",
        ] {
            assert!(!deployer_target_allowed(
                ENTITY_ALIVE | ENTITY_PUSH_IGNORED,
                || id
            ));
        }
        let registry_read = std::cell::Cell::new(false);
        assert!(!deployer_target_allowed(0, || {
            registry_read.set(true);
            "minecraft:armor_stand"
        }));
        assert!(!registry_read.get());
    }
}
