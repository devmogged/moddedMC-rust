//! Native Create 6.0.10 chain conveyor. The kinetic entity is the sole owner
//! of its relative links and packages; routes are rebuilt from live ports.
mod pickup;
mod riding;
mod targeting;
mod visual;
pub(super) use pickup::pre_use_ray;
pub(crate) use riding::Rider;
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};
pub(super) use targeting::use_item;
pub(crate) use visual::PackageVisuals;

use fastnbt::{IntArray, Value};
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{Block, BlockMaterial, Content, Placement, State, UNLOADED_STATE, World},
    entities::Entity,
    interaction::{BlockUseResult, UseBlock, UseOnBlock, UseResult},
    player_transactions::{self, SlotEdit},
};
use serde::{Deserialize, Serialize};

use crate::{
    STACKS, StateIds, WorldLevel,
    belt_inventory::{count, with_count},
    belt_tunnel::read,
    kinetics::{Kind, Kinetics, offset},
    logistics_chain_routes::{Offset, Routes},
    logistics_package as package,
    processing_recipes::item_id,
};

pub(crate) const ID: &str = "create:chain_conveyor";
const CHAIN: &str = "minecraft:iron_chain";
const CAPACITY: usize = 20;
const MAX_CONNECTIONS: usize = 4;

pub(crate) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Chain Conveyor",
            entity: ID,
            item_model: "create:item/chain_conveyor",
            states: &[State {
                properties: "",
                physical: "minecraft:stone",
                model: "create:block/chain_conveyor/block",
                // The release wheel is stationary; the companion displays
                // the wheel and rotating shaft separately as released OBJ meshes.
                rotating_model: "",
                x: 0,
                y: 0,
                orientation: [0., 0., 0., 1.],
                shape: &[],
            }],
        },
        Some(crate::placed_state),
    )?;
    content.set_block_material(
        registry,
        ID,
        &BlockMaterial {
            template: "minecraft:stone",
            hardness: None,
            map_color: None,
        },
    )
}

pub(crate) fn add_states(content: Content, ids: &mut StateIds) {
    ids.add(content, ID, "", Some(Kind::ChainConveyor));
}

pub(crate) fn place(args: &Placement<'_>, states: &StateIds) -> Option<u32> {
    for x in -1..=1 {
        for z in -1..=1 {
            if x == 0 && z == 0 {
                continue;
            }
            let id = read(args.world, offset(args.position, [x, 0, z]));
            if id == UNLOADED_STATE || states.kind(id) == Some(Kind::ChainConveyor) {
                return None;
            }
        }
    }
    Some(args.state)
}

pub(super) fn difference(from: Pos, to: Pos) -> Offset {
    [to.x - from.x, to.y - from.y, to.z - from.z]
}

fn length(offset: Offset) -> f32 {
    offset
        .map(|n| (n as f32).powi(2))
        .iter()
        .sum::<f32>()
        .sqrt()
}

pub(super) fn valid_connection(step: Offset) -> bool {
    if step.iter().any(|n| n.unsigned_abs() > 32) {
        return false;
    }
    let distance = length(step);
    let horizontal = length([step[0], 0, step[2]]) - 1.5;
    (2.5..32.).contains(&distance) && horizontal > 0. && (step[1].abs() as f32) <= horizontal
}

pub(super) fn chain_cost(step: Offset) -> u32 {
    ((length(step) / 2.5).round() as u32).max(1)
}

/// Match the release's inventory scan: other main slots, selected slot, offhand.
/// Commit every debit together, including a staged interaction hand.
fn pay_chains(world: World<'_>, player: Entity<'_>, cost: u32) -> bool {
    let Some(selected) = player.player_selected_slot().filter(|slot| *slot < 9) else {
        return false;
    };
    let mut remaining = cost as i32;
    let mut changes = Vec::new();
    for slot in (0..36)
        .filter(|slot| *slot != selected)
        .chain([selected, 40])
    {
        let Some(before) = player.player_inventory_stack(slot) else {
            continue;
        };
        let Ok(item) = fastnbt::from_bytes::<Value>(&before) else {
            return false;
        };
        if item_id(&item) != Some(CHAIN) || count(&item) <= 0 {
            continue;
        }
        let taken = remaining.min(count(&item));
        let rest = count(&item) - taken;
        let after = if rest == 0 {
            Vec::new()
        } else {
            let Ok(bytes) = fastnbt::to_bytes(&with_count(&item, rest)) else {
                return false;
            };
            bytes
        };
        changes.push((slot, before, after));
        remaining -= taken;
        if remaining == 0 {
            break;
        }
    }
    if remaining != 0 {
        return false;
    }
    let edits: Vec<_> = changes
        .iter()
        .map(|(slot, before, after)| SlotEdit {
            slot: *slot,
            expected: before,
            replacement: after,
        })
        .collect();
    player_transactions::require().is_ok_and(|tx| tx.compare(world, player, &edits, None))
}

fn array(step: Offset) -> IntArray {
    IntArray::new(step.to_vec())
}
fn decode(value: &IntArray) -> Option<Offset> {
    let step: Offset = (&value[..]).try_into().ok()?;
    valid_connection(step).then_some(step)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct ChainPackage {
    position: f32,
    item: Value,
    #[serde(skip)]
    just_flipped: bool,
    #[serde(skip)]
    visual_id: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Travel {
    target: IntArray,
    packages: Vec<ChainPackage>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub(super) struct Data {
    connections: Vec<IntArray>,
    travelling_packages: Vec<Travel>,
    looping_packages: Vec<ChainPackage>,
}

#[derive(Clone, Debug, Default)]
pub(super) struct Conveyor {
    pub(super) data: Data,
    routes: Routes,
    reversed: bool,
}

impl Conveyor {
    pub(super) fn load(data: Data, rpm: f32) -> Self {
        Self {
            data,
            reversed: rpm < 0.,
            routes: Routes::default(),
        }
    }

    pub(super) fn connections(&self) -> impl Iterator<Item = Offset> + '_ {
        self.data.connections.iter().filter_map(decode)
    }

    pub(super) fn connected(&self, step: Offset) -> bool {
        self.connections().any(|s| s == step)
    }

    pub(super) fn can_connect(&self, step: Offset) -> bool {
        valid_connection(step)
            && self.data.connections.len() < MAX_CONNECTIONS
            && !self.connected(step)
    }

    pub(super) fn connect(&mut self, step: Offset) {
        self.data.connections.push(array(step));
    }

    pub(super) fn disconnect(&mut self, step: Offset) -> Vec<ChainPackage> {
        self.data.connections.retain(|s| decode(s) != Some(step));
        self.routes.remove_connection(step);
        let mut dropped = Vec::new();
        self.data.travelling_packages.retain_mut(|travel| {
            if decode(&travel.target) == Some(step) {
                dropped.append(&mut travel.packages);
                false
            } else {
                true
            }
        });
        dropped
    }

    pub(super) fn all_packages(self) -> impl Iterator<Item = ChainPackage> {
        self.data.looping_packages.into_iter().chain(
            self.data
                .travelling_packages
                .into_iter()
                .flat_map(|s| s.packages),
        )
    }

    /// Display links on Smart Observers inspect packages looping around this
    /// wheel, not packages travelling along a connection.
    pub(super) fn looping_items(&self) -> impl Iterator<Item = &Value> {
        self.data
            .looping_packages
            .iter()
            .map(|package| &package.item)
    }

    fn can_accept(&self) -> bool {
        self.data.looping_packages.len() + self.data.travelling_packages.len() < CAPACITY
    }

    fn add_loop(&mut self, package: ChainPackage) {
        self.data.looping_packages.push(package);
    }

    fn add_travel(&mut self, step: Offset, package: ChainPackage) {
        if let Some(group) = self
            .data
            .travelling_packages
            .iter_mut()
            .find(|g| decode(&g.target) == Some(step))
        {
            group.packages.push(package);
        } else {
            self.data.travelling_packages.push(Travel {
                target: array(step),
                packages: vec![package],
            });
        }
    }
}

fn wrap(angle: f32) -> f32 {
    angle.rem_euclid(360.)
}

#[derive(Clone, Copy)]
struct Stats {
    tangent: f32,
    opposite: f32,
    length: f32,
}

fn stats(step: Offset, reverse: bool) -> Stats {
    let direction = (step[0] as f32).atan2(step[2] as f32).to_degrees();
    let sign = if reverse { -1. } else { 1. };
    let tangent = wrap(direction - 35. * sign);
    let opposite = wrap(tangent + 180. + 70. * sign);
    let (sx, sz) = tangent.to_radians().sin_cos();
    let (ex, ez) = opposite.to_radians().sin_cos();
    let dx = step[0] as f32 + 1.25 * (ex - sx);
    let dy = step[1] as f32;
    let dz = step[2] as f32 + 1.25 * (ez - sz);
    Stats {
        tangent,
        opposite,
        length: (dx * dx + dy * dy + dz * dz).sqrt(),
    }
}

/// Released ChainConveyorBlockEntity.getPackagePosition, shared by the port
/// render projection. It uses the persisted signed target after reversal.
pub(super) fn visual_target_position(
    world: World<'_>,
    port: Pos,
    target: &crate::logistics_port::ChainTarget,
) -> Option<[f64; 3]> {
    let [dx, dy, dz] = <Offset>::try_from(&target.relative_pos[..]).ok()?;
    let from = Pos {
        x: port.x.checked_add(dx)?,
        y: port.y.checked_add(dy)?,
        z: port.z.checked_add(dz)?,
    };
    if crate::states()?.kind(read(world, from)) != Some(Kind::ChainConveyor)
        || !target.chain_pos.is_finite()
    {
        return None;
    }
    let step = match target.connection.as_ref() {
        Some(connection) => Some(decode(connection)?),
        None => None,
    };
    Some(package_position(from, target.chain_pos, step, target.flipped).0)
}

/// The released loop/straight position and yaw, shared by ports and packages.
fn package_position(
    from: Pos,
    position: f32,
    step: Option<Offset>,
    reverse: bool,
) -> ([f64; 3], f32) {
    let mut base = [
        f64::from(from.x) + 0.5,
        f64::from(from.y) + 0.375,
        f64::from(from.z) + 0.5,
    ];
    let yaw = if let Some(step) = step {
        let geometry = stats(step, reverse);
        let (sx, sz) = geometry.tangent.to_radians().sin_cos();
        let (ex, ez) = geometry.opposite.to_radians().sin_cos();
        let dx = step[0] as f32 + 1.25 * (ex - sx);
        let dz = step[2] as f32 + 1.25 * (ez - sz);
        let t = (position / geometry.length).clamp(0., 1.);
        base[0] += f64::from(1.25 * sx + t * dx);
        base[1] += f64::from(t * step[1] as f32);
        base[2] += f64::from(1.25 * sz + t * dz);
        dx.atan2(dz).to_degrees() - 90.
    } else {
        let (x, z) = position.to_radians().sin_cos();
        base[0] += f64::from(0.875 * x);
        base[2] += f64::from(0.875 * z);
        position + if reverse { 180. } else { 0. }
    };
    (base, yaw)
}

/// Nearest point on the released straight-chain geometry, in blocks along
/// the link. The Frogport must reach upwards and no farther than five blocks.
fn projected_target(from: Pos, to: Pos, port: Pos, reverse: bool) -> Option<f32> {
    let step = difference(from, to);
    if !valid_connection(step) {
        return None;
    }
    let geometry = stats(step, reverse);
    let (sx, sz) = geometry.tangent.to_radians().sin_cos();
    let (ex, ez) = geometry.opposite.to_radians().sin_cos();
    let start = [1.25 * sx, 0.375, 1.25 * sz];
    let delta = [
        step[0] as f32 + 1.25 * (ex - sx),
        step[1] as f32,
        step[2] as f32 + 1.25 * (ez - sz),
    ];
    let relative = difference(from, port).map(|n| n as f32);
    let origin = std::array::from_fn::<_, 3, _>(|i| relative[i] - start[i]);
    let t = (origin.iter().zip(delta).map(|(a, b)| a * b).sum::<f32>() / geometry.length.powi(2))
        .clamp(0., 1.);
    let gap = std::array::from_fn::<_, 3, _>(|i| t * delta[i] - origin[i]);
    (gap[1] >= 0. && gap.iter().map(|v| v * v).sum::<f32>() <= 25.).then_some(t * geometry.length)
}

fn crossed(before: f32, after: f32, threshold: f32, reverse: bool) -> bool {
    let signed = |a: f32| {
        let delta = (a - threshold + 180.).rem_euclid(360.) - 180.;
        if delta > 0. {
            1
        } else if delta < 0. {
            -1
        } else {
            0
        }
    };
    let a = signed(before);
    let b = signed(after);
    if reverse { a > b } else { a < b }
}

fn package_valid(item: &Value) -> bool {
    count(item) == 1
        && item_id(item).is_some_and(package::is_package)
        && package::contents(item).is_some()
}

pub(super) fn drop_packages(
    world: World<'_>,
    pos: Pos,
    packages: impl IntoIterator<Item = ChainPackage>,
) {
    let Some(stacks) = STACKS.get() else {
        return;
    };
    for package in packages {
        if let Ok(bytes) = fastnbt::to_bytes(&package.item) {
            let _ = stacks.spawn(
                world,
                [
                    f64::from(pos.x) + 0.5,
                    f64::from(pos.y) + 0.5,
                    f64::from(pos.z) + 0.5,
                ],
                [0.; 3],
                &bytes,
            );
        }
    }
}

#[derive(Clone, Copy)]
struct Selection {
    pos: Pos,
    incarnation: u64,
    expires: u64,
}
static SELECTIONS: LazyLock<Mutex<HashMap<(usize, i32), Selection>>> =
    LazyLock::new(Mutex::default);
#[derive(Clone, Copy)]
struct PortSelection {
    first: Selection,
    angle: f32,
    second: Option<Selection>,
    direct: Option<bool>,
}
type PortSelections = HashMap<(usize, i32), PortSelection>;
static PORT_SELECTIONS: LazyLock<Mutex<PortSelections>> = LazyLock::new(Mutex::default);
static SUPPRESSED_CHAIN_DROPS: LazyLock<Mutex<HashMap<(usize, Pos), u64>>> =
    LazyLock::new(Mutex::default);

fn suppress_chain_drops(world: World<'_>, pos: Pos) {
    let now = moddedmc_api::tick_count();
    let mut breaks = SUPPRESSED_CHAIN_DROPS
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    breaks.retain(|_, tick| now.saturating_sub(*tick) < 20);
    breaks.insert((world.id(), pos), now);
}

pub(super) fn player_will_destroy(ctx: &moddedmc_api::interaction::PlayerWillDestroy<'_>) {
    if ctx.creative
        && crate::states().is_some_and(|s| s.kind(ctx.state) == Some(Kind::ChainConveyor))
    {
        suppress_chain_drops(ctx.world, ctx.position);
    }
}

/// ChainConveyorBlock.onSneakWrenched returns the endpoint and its chains to
/// the player. Normal destruction still drops the chains on the ground.
pub(super) fn wrench_pickup(ctx: &UseOnBlock<'_>) -> Option<UseResult> {
    if ctx.item != crate::WRENCH || !ctx.sneaking || !ctx.player.is_some_and(|p| p.may_build()) {
        return None;
    }
    let states = crate::states()?;
    let world = ctx.world;
    let pos = ctx.position;
    if states.kind(read(world, pos)) != Some(Kind::ChainConveyor) {
        return None;
    }
    let drops = if ctx.creative {
        Vec::new()
    } else {
        world.block_drops(pos, None)?
    };
    let costs = crate::with_world(world, |kinetics| {
        if states.kind(read(world, pos)) != Some(Kind::ChainConveyor) {
            return None;
        }
        let conveyor = kinetics.get(pos)?.conveyor.as_ref()?;
        let costs = conveyor.connections().map(chain_cost).collect::<Vec<_>>();
        suppress_chain_drops(world, pos);
        if !world.destroy(pos, false) {
            SUPPRESSED_CHAIN_DROPS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&(world.id(), pos));
            return None;
        }
        Some(costs)
    });
    let Some(costs) = costs else {
        return Some(UseResult::Fail);
    };
    if !ctx.creative {
        for stack in drops {
            ctx.give(&stack);
        }
        for cost in costs {
            if let Ok(bytes) = fastnbt::to_bytes(&fastnbt::nbt!({"id":CHAIN,"count":cost as i32})) {
                ctx.give(&bytes);
            }
        }
    }
    if let Some(effects) = crate::EFFECTS.get() {
        let coords = [pos.x, pos.y, pos.z];
        let pitch = 0.75 * (0.5 + 0.5 * crate::decor::wrench_pitch(coords));
        for sound in [
            "minecraft:entity.item.pickup",
            "minecraft:block.netherite_block.hit",
        ] {
            effects.play_sound(
                world,
                coords.map(|n| f64::from(n) + 0.5),
                sound,
                moddedmc_api::effects::SOUND_BLOCKS,
                0.25,
                pitch,
            );
        }
    }
    Some(UseResult::Success)
}

pub(super) fn remove(
    world: World<'_>,
    kinetics: &mut Kinetics,
    level: &mut dyn crate::kinetics::Level,
    pos: Pos,
) {
    let old = kinetics
        .get(pos)
        .and_then(|be| be.conveyor.as_deref())
        .cloned();
    kinetics.remove(level, pos);
    let suppress = SUPPRESSED_CHAIN_DROPS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&(world.id(), pos))
        .is_some_and(|tick| moddedmc_api::tick_count().saturating_sub(tick) < 20);
    let Some(old) = old else {
        return;
    };
    for step in old.connections() {
        let target = offset(pos, step);
        if let Some(be) = kinetics.get_mut(target)
            && let Some(other) = &mut be.conveyor
        {
            let dropped = other.disconnect(step.map(|v| -v));
            drop_packages(world, target, dropped);
            be.dirty = true;
        }
        if !suppress && let Some(stacks) = STACKS.get() {
            let item = fastnbt::nbt!({"id": CHAIN, "count": chain_cost(step) as i32});
            if let Ok(bytes) = fastnbt::to_bytes(&item) {
                let _ = stacks.spawn(
                    world,
                    [
                        f64::from(pos.x) + 0.5,
                        f64::from(pos.y) + 0.5,
                        f64::from(pos.z) + 0.5,
                    ],
                    [0.; 3],
                    &bytes,
                );
            }
        }
    }
    drop_packages(world, pos, old.all_packages());
}

pub(super) fn player_placed(
    world: World<'_>,
    player: moddedmc_api::entities::Entity<'_>,
    pos: Pos,
    state: u32,
) {
    if crate::CONTENT
        .get()
        .and_then(|c| c.state(crate::logistics_port::FROG))
        != Some(state)
    {
        return;
    }
    let Some(selection) = PORT_SELECTIONS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&(world.id(), player.id()))
    else {
        return;
    };
    if selection.first.expires <= moddedmc_api::tick_count()
        || world
            .entity_snapshot(selection.first.pos)
            .is_none_or(|s| s.incarnation != selection.first.incarnation)
    {
        return;
    }
    let target = crate::with_world(world, |kinetics| {
        let from = selection.first.pos;
        let be = kinetics.get(from)?;
        let reverse = be.conveyor.as_ref()?.reversed;
        if let Some(second) = selection.second {
            if second.expires <= moddedmc_api::tick_count()
                || world
                    .entity_snapshot(second.pos)
                    .is_none_or(|s| s.incarnation != second.incarnation)
            {
                return None;
            }
            let step = difference(from, second.pos);
            if !be.conveyor.as_ref()?.connected(step)
                || !kinetics
                    .get(second.pos)?
                    .conveyor
                    .as_ref()?
                    .connected(step.map(|v| -v))
            {
                return None;
            }
            if let Some(flipped) = selection.direct {
                let length = stats(step, flipped).length;
                let distance = selection.angle.clamp(0., length);
                let anchor = package_position(from, distance, Some(step), flipped).0;
                let diff = [
                    anchor[0] - f64::from(pos.x) - 0.5,
                    anchor[1] - f64::from(pos.y),
                    anchor[2] - f64::from(pos.z) - 0.5,
                ];
                if diff[1] < 0. || diff.iter().map(|v| v * v).sum::<f64>() > 25. {
                    return None;
                }
                if flipped != reverse {
                    return Some((
                        second.pos,
                        length - distance,
                        reverse,
                        Some(step.map(|v| -v)),
                    ));
                }
                Some((from, distance, reverse, Some(step)))
            } else {
                let distance = projected_target(from, second.pos, pos, reverse)?;
                Some((from, distance, reverse, Some(step)))
            }
        } else {
            Some((from, selection.angle, reverse, None))
        }
    });
    if let Some((from, distance, reverse, connection)) = target {
        crate::logistics_port::attach_chain(world, pos, from, distance, reverse, connection);
    }
}

/// Endpoint selection is retained alongside direct strand targeting.
pub(super) fn use_block(ctx: &mut UseBlock<'_>, states: &'static StateIds) -> BlockUseResult {
    let Some(player) = ctx.player.filter(|p| p.may_build()) else {
        return BlockUseResult::Pass;
    };
    if !ctx.with_item {
        return BlockUseResult::Pass;
    }
    let Some(item) = ctx
        .stack
        .read()
        .and_then(|b| fastnbt::from_bytes::<Value>(&b).ok())
    else {
        return BlockUseResult::Pass;
    };
    if item_id(&item) == Some(crate::logistics_port::FROG) {
        let Some(current) = ctx.world.entity_snapshot(ctx.position) else {
            return BlockUseResult::Fail;
        };
        let now = moddedmc_api::tick_count();
        let angle = targeting::loop_angle(f64::from(ctx.hit[0]) - 0.5, f64::from(ctx.hit[2]) - 0.5);
        let mut selections = PORT_SELECTIONS
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        selections.retain(|_, s| s.first.expires > now);
        let key = (ctx.world.id(), player.id());
        let current_selection = Selection {
            pos: ctx.position,
            incarnation: current.incarnation,
            expires: now.saturating_add(1200),
        };
        if let Some(old) = selections.get_mut(&key)
            && old.second.is_none()
            && old.direct.is_none()
            && old.first.pos != ctx.position
            && ctx
                .world
                .entity_snapshot(old.first.pos)
                .is_some_and(|s| s.incarnation == old.first.incarnation)
        {
            let step = difference(old.first.pos, ctx.position);
            if crate::with_world(ctx.world, |kinetics| {
                kinetics
                    .get(old.first.pos)
                    .and_then(|be| be.conveyor.as_ref())
                    .is_some_and(|c| c.connected(step))
                    && kinetics
                        .get(ctx.position)
                        .and_then(|be| be.conveyor.as_ref())
                        .is_some_and(|c| c.connected(step.map(|v| -v)))
            }) {
                old.second = Some(current_selection);
                old.first.expires = current_selection.expires;
                ctx.action_bar("Straight chain selected; place Frogport within reach");
                return BlockUseResult::Success;
            }
        }
        selections.insert(
            key,
            PortSelection {
                first: current_selection,
                angle,
                second: None,
                direct: None,
            },
        );
        ctx.action_bar("Conveyor target selected; place Frogport nearby");
        return BlockUseResult::Success;
    }
    if item_id(&item).is_some_and(riding::rideable) {
        if ctx.sneaking {
            return BlockUseResult::Pass;
        }
        let angle = targeting::loop_angle(f64::from(ctx.hit[0]) - 0.5, f64::from(ctx.hit[2]) - 0.5);
        let mounted = crate::with_world(ctx.world, |kinetics| {
            let Some(be) = kinetics
                .get(ctx.position)
                .filter(|be| be.conveyor.is_some())
            else {
                return false;
            };
            let reversed = be.get_speed() < 0.;
            riding::embark(kinetics, player.id(), ctx.position, None, angle, reversed);
            true
        });
        if mounted {
            ctx.action_bar("Riding chain conveyor; sneak to dismount");
            return BlockUseResult::Success;
        }
        return BlockUseResult::Fail;
    }
    if item_id(&item) == Some(CHAIN) {
        let now = moddedmc_api::tick_count();
        let key = (ctx.world.id(), player.id());
        let Some(current) = ctx.world.entity_snapshot(ctx.position) else {
            return BlockUseResult::Success;
        };
        let old = {
            let mut selections = SELECTIONS.lock().unwrap_or_else(PoisonError::into_inner);
            selections.retain(|_, s| s.expires > now);
            if ctx.sneaking {
                selections.remove(&key);
                return BlockUseResult::Success;
            }
            if let Some(old) = selections.remove(&key) {
                old
            } else {
                selections.insert(
                    key,
                    Selection {
                        pos: ctx.position,
                        incarnation: current.incarnation,
                        expires: now.saturating_add(1200),
                    },
                );
                ctx.action_bar("Chain Conveyor selected");
                return BlockUseResult::Success;
            }
        };
        let step = difference(old.pos, ctx.position);
        if !valid_connection(step)
            || ctx
                .world
                .entity_snapshot(old.pos)
                .is_none_or(|s| s.incarnation != old.incarnation)
        {
            ctx.action_bar("Invalid Chain Conveyor connection");
            return BlockUseResult::Success;
        }
        let cost = chain_cost(step);
        let connected = crate::with_world(ctx.world, |kinetics| {
            // Validate both endpoints under the same kinetic lock before
            // debiting. An existing link or full endpoint costs nothing.
            if !kinetics.can_connect_conveyors(old.pos, ctx.position) {
                ctx.action_bar("Invalid Chain Conveyor connection");
                return false;
            }
            if !ctx.creative && !pay_chains(ctx.world, player, cost) {
                ctx.action_bar("Not enough chains or inventory changed");
                return false;
            }
            let mut level = WorldLevel {
                world: ctx.world,
                states,
            };
            let connected = kinetics.connect_conveyors(&mut level, old.pos, ctx.position);
            if connected {
                crate::flush(ctx.world, kinetics);
            }
            connected
        });
        if connected {
            ctx.action_bar("Chain Conveyors connected");
        }
        // An attempted connection is handled even when rejected. Do not
        // let the vanilla chain item place a block at the clicked face.
        return BlockUseResult::Success;
    }
    if !package_valid(&item) {
        return BlockUseResult::Pass;
    }
    let angle = targeting::loop_angle(f64::from(ctx.hit[0]) - 0.5, f64::from(ctx.hit[2]) - 0.5);
    let inserted = targeting::insert_loop(ctx.world, ctx.position, angle, item);
    if inserted {
        if !ctx.creative {
            ctx.stack.shrink(1);
        }
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    }
}

// Routing advertisement and movement are ticked on Create's actual RPM,
// after kinetic propagation. A port is accepted only on threshold crossing.
pub(super) fn tick(world: World<'_>, kinetics: &mut Kinetics) {
    let positions = kinetics.positions(|k| k == Kind::ChainConveyor);
    let mut ready = crate::logistics_port::ready_deposits(world);
    let mut ports: HashMap<Pos, Vec<(Pos, f32, Option<String>)>> = HashMap::new();
    type TravelPort = (Pos, Offset, f32, Option<String>);
    let mut travel_ports: HashMap<Pos, Vec<TravelPort>> = HashMap::new();
    if !positions.is_empty() {
        for (pos, target, filter) in crate::logistics_port::chain_ports(world) {
            let Ok(step) = <Offset>::try_from(&target.relative_pos[..]) else {
                continue;
            };
            if let Some(connection) = &target.connection {
                let Some(mut connection) = decode(connection) else {
                    continue;
                };
                if step.iter().any(|v| v.unsigned_abs() > 39) {
                    continue;
                }
                let mut from = offset(pos, step);
                let Some(be) = kinetics.get(from) else {
                    continue;
                };
                let other = offset(from, connection);
                if !be
                    .conveyor
                    .as_ref()
                    .is_some_and(|c| c.connected(connection))
                    || !kinetics
                        .get(other)
                        .and_then(|be| be.conveyor.as_ref())
                        .is_some_and(|c| c.connected(connection.map(|v| -v)))
                {
                    continue;
                }
                let reverse = be.get_speed() < 0.;
                let old_length = stats(connection, target.flipped).length;
                let mut distance = target.chain_pos;
                if !(0. ..=old_length).contains(&distance) {
                    continue;
                }
                if reverse != target.flipped {
                    from = other;
                    connection = connection.map(|v| -v);
                    distance = (old_length - distance).clamp(0., stats(connection, reverse).length);
                    if !crate::logistics_port::reverse_chain_target(
                        world,
                        pos,
                        &target,
                        difference(pos, from),
                        connection,
                        distance,
                    ) {
                        continue;
                    }
                }
                travel_ports
                    .entry(from)
                    .or_default()
                    .push((pos, connection, distance, filter));
                continue;
            }
            if step.iter().any(|v| v.unsigned_abs() > 7) {
                continue;
            }
            ports
                .entry(offset(pos, step))
                .or_default()
                .push((pos, wrap(target.chain_pos), filter));
        }
    }
    for &pos in &positions {
        let Some((rpm, mut conveyor)) = kinetics
            .get_mut(pos)
            .and_then(|be| Some((be.get_speed(), be.conveyor.take()?)))
        else {
            continue;
        };
        let mut connections: Vec<_> = conveyor.connections().collect();
        let mut changed = false;
        connections.retain(|&step| {
            let target = offset(pos, step);
            if read(world, target) == UNLOADED_STATE {
                return true;
            }
            if kinetics
                .get(target)
                .and_then(|be| be.conveyor.as_ref())
                .is_some_and(|c| c.connected(step.map(|v| -v)))
            {
                return true;
            }
            drop_packages(world, pos, conveyor.disconnect(step));
            changed = true;
            false
        });
        conveyor.routes.tick();
        let connected_ports = ports.get(&pos).map(Vec::as_slice).unwrap_or_default();
        let connected_travel_ports = travel_ports
            .get(&pos)
            .map(Vec::as_slice)
            .unwrap_or_default();
        // A deposit already in flight is committed at its sixth tick, even
        // if the motor has stopped. The release only checks the actual target
        // and connection at commit; speed/capacity gate the initial pull.
        for (port, angle, _) in connected_ports {
            if ready.remove(port)
                && let Some(item) = crate::logistics_port::take_ready_deposit(world, *port)
            {
                conveyor.add_loop(ChainPackage {
                    position: *angle,
                    item,
                    just_flipped: false,
                    visual_id: 0,
                });
                changed = true;
            }
        }
        for (port, step, distance, _) in connected_travel_ports {
            if connections.contains(step)
                && ready.remove(port)
                && let Some(item) = crate::logistics_port::take_ready_deposit(world, *port)
            {
                conveyor.add_travel(
                    *step,
                    ChainPackage {
                        position: *distance,
                        item,
                        just_flipped: false,
                        visual_id: 0,
                    },
                );
                changed = true;
            }
        }
        for (_, _, filter) in connected_ports {
            if let Some(filter) = filter {
                conveyor.routes.receive_port(filter, [0; 3]);
            }
        }
        for (_, step, _, filter) in connected_travel_ports {
            if connections.contains(step)
                && let Some(filter) = filter
            {
                conveyor.routes.receive_port(filter, *step);
            }
        }
        if conveyor.routes.should_advertise() {
            for &step in &connections {
                if let Some(other) = kinetics
                    .get_mut(offset(pos, step))
                    .and_then(|be| be.conveyor.as_mut())
                    && other.connected(step.map(|v| -v))
                {
                    conveyor.routes.advertise_to(step, &mut other.routes);
                }
            }
            conveyor.routes.advertised();
        }
        let reverse = rpm < 0.;
        if rpm != 0. {
            if reverse != conveyor.reversed {
                for group in &mut conveyor.data.travelling_packages {
                    let Some(step) = decode(&group.target) else {
                        continue;
                    };
                    let Some(other) = kinetics.get_mut(offset(pos, step)) else {
                        continue;
                    };
                    let Some(target) = &mut other.conveyor else {
                        continue;
                    };
                    let back = step.map(|v| -v);
                    if !target.connected(back) {
                        continue;
                    }
                    let mut keep = Vec::new();
                    for mut item in group.packages.drain(..) {
                        if item.just_flipped {
                            keep.push(item);
                            continue;
                        }
                        item.just_flipped = true;
                        item.position = length(step) - 22. / 16. - item.position;
                        target.add_travel(back, item);
                        other.dirty = true;
                        changed = true;
                    }
                    group.packages = keep;
                }
                conveyor.reversed = reverse;
            }
            let speed = rpm / 360.;
            let distance = speed.abs();
            let degrees = (speed / (std::f32::consts::PI * 1.5)) * 360.;
            for group in &mut conveyor.data.travelling_packages {
                let Some(step) = decode(&group.target) else {
                    continue;
                };
                if !connections.contains(&step) {
                    continue;
                }
                let stats = stats(step, reverse);
                let mut keep = Vec::new();
                for mut item in group.packages.drain(..) {
                    item.just_flipped = false;
                    let previous = item.position;
                    item.position = (item.position + distance).min(stats.length);
                    changed |= previous != item.position;
                    if connected_travel_ports
                        .iter()
                        .any(|(port, connection, threshold, filter)| {
                            if *connection != step
                                || previous > *threshold
                                || !filter.as_ref().is_some_and(|f| {
                                    package::match_address(package::address(&item.item), f)
                                })
                            {
                                return false;
                            }
                            if item.position >= *threshold {
                                return crate::logistics_port::receive_from_chain(
                                    world, *port, &item.item,
                                );
                            }
                            if (item.position + distance * 4.).min(stats.length) >= *threshold {
                                crate::logistics_port::anticipate_chain(world, *port);
                            }
                            false
                        })
                    {
                        changed = true;
                        continue;
                    }
                    if item.position >= stats.length
                        && let Some(other) = kinetics.get_mut(offset(pos, step))
                        && let Some(target) = &mut other.conveyor
                        && target.connected(step.map(|v| -v))
                    {
                        item.position = stats.opposite;
                        target.add_loop(item);
                        other.dirty = true;
                        changed = true;
                    } else {
                        keep.push(item);
                    }
                }
                group.packages = keep;
            }
            let looping = std::mem::take(&mut conveyor.data.looping_packages);
            for mut item in looping {
                item.just_flipped = false;
                let before = item.position;
                item.position = wrap(before + degrees);
                changed |= before != item.position;
                if connected_ports.iter().any(|(port, angle, filter)| {
                    if !filter
                        .as_ref()
                        .is_some_and(|f| package::match_address(package::address(&item.item), f))
                    {
                        return false;
                    }
                    if crossed(before, item.position, *angle, reverse) {
                        return crate::logistics_port::receive_from_chain(world, *port, &item.item);
                    }
                    if crossed(before, wrap(item.position + degrees * 4.), *angle, reverse) {
                        crate::logistics_port::anticipate_chain(world, *port);
                    }
                    false
                }) {
                    changed = true;
                    continue;
                }
                let step = conveyor.routes.exit(package::address(&item.item));
                if connections.contains(&step)
                    && crossed(before, item.position, stats(step, reverse).tangent, reverse)
                    && kinetics
                        .get(offset(pos, step))
                        .and_then(|be| be.conveyor.as_ref())
                        .is_some_and(|target| target.data.looping_packages.len() < CAPACITY)
                {
                    item.position = 0.;
                    conveyor.add_travel(step, item);
                } else {
                    conveyor.add_loop(item);
                }
            }
            if moddedmc_api::tick_count().is_multiple_of(11) {
                for (port, _, _) in connected_ports {
                    if !conveyor.can_accept() {
                        break;
                    }
                    let _ = crate::logistics_port::begin_outbound(world, *port);
                }
                for (port, step, _, _) in connected_travel_ports {
                    if !connections.contains(step)
                        || !kinetics
                            .get(offset(pos, *step))
                            .and_then(|be| be.conveyor.as_ref())
                            .is_some_and(|c| c.can_accept())
                    {
                        continue;
                    }
                    let _ = crate::logistics_port::begin_outbound(world, *port);
                }
            }
        }
        if let Some(be) = kinetics.get_mut(pos) {
            be.conveyor = Some(conveyor);
            be.dirty |= changed;
        }
    }
    // A missing or disconnected destination fails the released export and
    // drops the original package at the port rather than silently losing it.
    for port in ready {
        crate::logistics_port::drop_ready_deposit(world, port);
    }
    let mut visuals = std::mem::take(&mut kinetics.chain_package_visuals);
    visuals.tick(world, kinetics, &positions);
    kinetics.chain_package_visuals = visuals;
    riding::tick(world, kinetics);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn geometry_limits_cost_and_signed_branch() {
        assert!(valid_connection([4, 0, 0]));
        assert!(!valid_connection([0, 4, 0]));
        assert!(!valid_connection([4, 3, 0]));
        assert!(!valid_connection([32, 0, 0]));
        assert_eq!(chain_cost([6, 0, 0]), 2);
        assert!((stats([4, 0, 0], false).tangent - 55.).abs() < 0.001);
        assert!((stats([4, 0, 0], true).tangent - 125.).abs() < 0.001);
        assert!(crossed(359., 2., 0., false));
        assert!(crossed(2., 359., 0., true));
        assert!(!crossed(179., 182., 0., false));
    }
    #[test]
    fn straight_target_projects_to_release_segment_and_checks_reach() {
        let from = Pos { x: 0, y: 2, z: 0 };
        let to = Pos { x: 12, y: 2, z: 0 };
        let port = Pos { x: 6, y: 1, z: 2 };
        let a = projected_target(from, to, port, false).unwrap();
        let b = projected_target(to, from, port, true).unwrap();
        assert!((a + b - stats([12, 0, 0], false).length).abs() < 0.001);
        assert!(projected_target(from, to, Pos { y: 3, ..port }, false).is_none());
        assert!(projected_target(from, to, Pos { z: 10, ..port }, false).is_none());
    }
    #[test]
    fn release_nbt_and_unstackable_package_roundtrip() {
        let mut conveyor = Conveyor::default();
        conveyor.connect([6, 0, 0]);
        let item = fastnbt::nbt!({"id":"create:cardboard_package_12x12","count":1i32});
        conveyor.add_travel(
            [6, 0, 0],
            ChainPackage {
                position: 2.25,
                item: item.clone(),
                just_flipped: false,
                visual_id: 0,
            },
        );
        let bytes = fastnbt::to_bytes(&conveyor.data).unwrap();
        let data: Data = fastnbt::from_bytes(&bytes).unwrap();
        assert_eq!(data, conveyor.data);
        let mut restored = Conveyor::load(data, 16.);
        assert_eq!(restored.connections().collect::<Vec<_>>(), vec![[6, 0, 0]]);
        let drops = restored.disconnect([6, 0, 0]);
        assert_eq!(drops.len(), 1);
        assert_eq!(drops[0].item, item);
        assert!(restored.disconnect([6, 0, 0]).is_empty());
    }
}
