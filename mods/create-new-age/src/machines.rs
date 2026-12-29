//! Live generator coils and carbon brushes through Create's public kinetic ABI.
use std::{
    collections::HashMap,
    sync::{
        LazyLock, Mutex, OnceLock, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, Block, BlockMaterial, Content, ContentEvent, Place, Placement, State, World},
    fluid_world::{self, FluidWorld},
    interaction::{BlockUseResult, UseBlock},
    services::create_kinetics::{self, Drive, Kinetics},
    tags::{self, Tags},
};

use crate::generator_coil::{Axis, GeneratorCoil, magnet_offsets, stress_with_magnets};

pub const COIL: &str = crate::release_machine_owners::GENERATOR_COIL[0];
pub const BRUSH: &str = crate::release_machine_owners::CARBON_BRUSHES[0];
use crate::release_stress::GENERATOR_COIL_IMPACT as BASE_STRESS;
const AXES: [&str; 3] = ["x", "y", "z"];
pub(crate) const FACES: [&str; 6] = ["down", "up", "north", "south", "west", "east"];
const OFFSETS: [[i32; 3]; 6] = [
    [0, -1, 0],
    [0, 1, 0],
    [0, 0, -1],
    [0, 0, 1],
    [-1, 0, 0],
    [1, 0, 0],
];
const ROTATIONS: [(i16, i16); 6] = [(180, 0), (0, 0), (90, 0), (90, 180), (90, 270), (90, 90)];
const HALF: f32 = std::f32::consts::FRAC_1_SQRT_2;
static KINETICS: OnceLock<Kinetics> = OnceLock::new();
static TAGS: OnceLock<Tags> = OnceLock::new();
static FLUID_WORLD: OnceLock<FluidWorld> = OnceLock::new();
static WORLDS: LazyLock<Mutex<HashMap<usize, HashMap<Pos, Machine>>>> =
    LazyLock::new(Mutex::default);
static HAS_WORLDS: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Kind {
    Coil(u8),
    Brush(u8),
}

impl Kind {
    fn shaft(self) -> (u8, u8) {
        match self {
            Self::Coil(axis) => crate::release_stress::GENERATOR_COIL_SHAFT[usize::from(axis)],
            Self::Brush(face) => crate::release_stress::CARBON_BRUSHES_SHAFT[usize::from(face)],
        }
    }
    fn axis(self) -> u8 {
        self.shaft().0
    }
    fn drive(self, stress: f32) -> Drive {
        let (axis, mask) = self.shaft();
        Drive::consumer(axis, mask, stress)
    }
}

pub(crate) fn face_axis(face: u8) -> u8 {
    match face {
        0 | 1 => 1,
        2 | 3 => 2,
        _ => 0,
    }
}

pub(crate) fn orientation(axis: u8) -> [f32; 4] {
    match axis {
        0 => [0., 0., -HALF, HALF],
        2 => [HALF, 0., 0., HALF],
        _ => [0., 0., 0., 1.],
    }
}

fn offset(pos: Pos, [x, y, z]: [i32; 3]) -> Pos {
    pos.offset(x, y, z)
}

pub(crate) fn relative(pos: Pos, face: u8) -> Pos {
    offset(pos, OFFSETS[usize::from(face)])
}

fn kind(content: Content, state: u32) -> Option<Kind> {
    static STATES: OnceLock<HashMap<u32, Kind>> = OnceLock::new();
    STATES
        .get_or_init(|| {
            AXES.iter()
                .enumerate()
                .filter_map(|(i, axis)| {
                    content
                        .state(&format!("{COIL}[axis={axis}]"))
                        .map(|s| (s, Kind::Coil(i as u8)))
                })
                .chain(FACES.iter().enumerate().filter_map(|(i, face)| {
                    content
                        .state(&format!("{BRUSH}[facing={face}]"))
                        .map(|s| (s, Kind::Brush(i as u8)))
                }))
                .collect()
        })
        .get(&state)
        .copied()
}

pub fn is_machine(content: Content, state: u32) -> bool {
    kind(content, state).is_some()
}

pub(crate) fn is_brush(content: Content, state: u32) -> bool {
    matches!(kind(content, state), Some(Kind::Brush(_)))
}

/// The release does not persist the brush's temporary energy buffer, only
/// lastOutput. Reject stale incarnations and reentrant producer callbacks.
pub(crate) fn extract_brush(
    content: Content,
    world: World<'_>,
    pos: Pos,
    amount: i64,
    simulate: bool,
) -> i64 {
    let Some(snapshot) = world
        .entity_snapshot(pos)
        .filter(|s| is_brush(content, s.state))
    else {
        return 0;
    };
    extract_brush_incarnation(world, pos, snapshot.incarnation, amount, simulate)
}

fn extract_brush_incarnation(
    world: World<'_>,
    pos: Pos,
    incarnation: u64,
    amount: i64,
    simulate: bool,
) -> i64 {
    let Ok(mut worlds) = WORLDS.try_lock() else {
        return 0;
    };
    let Some(brush) = worlds
        .get_mut(&world.id())
        .and_then(|machines| machines.get_mut(&pos))
        .filter(|m| {
            matches!(m.kind, Kind::Brush(_)) && m.incarnation == incarnation && m.registered
        })
    else {
        return 0;
    };
    let moved = amount.max(0).min(brush.brush_energy.max(0));
    if !simulate {
        brush.brush_energy -= moved;
    }
    moved
}

/// Both released generation blocks inherit Create's default wrench rotation.
pub fn wrench(content: Content, world: World<'_>, pos: Pos, face: u8) -> Option<bool> {
    let snapshot = world.entity_snapshot(pos)?;
    let selector = match kind(content, snapshot.state)? {
        Kind::Coil(axis) => format!(
            "{COIL}[axis={}]",
            AXES[usize::from(crate::thermal_model::wrench_axis(axis, face)?)]
        ),
        Kind::Brush(facing) => format!(
            "{BRUSH}[facing={}]",
            FACES[usize::from(crate::thermal_model::wrench_facing(facing, face)?)]
        ),
    };
    let state = content.state(&selector)?;
    if world.can_survive(pos, state) != Some(true) {
        return None;
    }
    if state == snapshot.state {
        return Some(false);
    }
    world
        .compare_replace_entity(pos, &snapshot, state, Some(&snapshot.nbt))
        .then_some(true)
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    let _ = KINETICS.set(create_kinetics::require()?);
    let _ = TAGS.set(tags::require()?);
    let _ = FLUID_WORLD.set(fluid_world::require()?);
    Ok(())
}

fn magnet_axis(axis: u8) -> Axis {
    match axis {
        0 => Axis::X,
        1 => Axis::Y,
        _ => Axis::Z,
    }
}

/// Search the clicked ring first, then positive and negative coils at each
/// distance below maxCoils. Each candidate uses its own ring orientation.
fn magnet_target(
    origin: Pos,
    axis: u8,
    limit: usize,
    mut coil_axis: impl FnMut(Pos) -> Option<u8>,
    mut replaceable: impl FnMut(Pos) -> bool,
) -> Option<Pos> {
    let mut ring = |pos, axis| {
        magnet_offsets(magnet_axis(axis))
            .into_iter()
            .map(|delta| offset(pos, delta))
            .find(|&p| replaceable(p))
    };
    if let Some(target) = ring(origin, axis) {
        return Some(target);
    }
    for distance in 1..limit {
        let distance = i32::try_from(distance).ok()?;
        for signed in [distance, -distance] {
            let mut pos = origin;
            let coord = match axis {
                0 => &mut pos.x,
                1 => &mut pos.y,
                _ => &mut pos.z,
            };
            let Some(value) = coord.checked_add(signed) else {
                continue;
            };
            *coord = value;
            if let Some(axis) = coil_axis(pos)
                && let Some(target) = ring(pos, axis)
            {
                return Some(target);
            }
        }
    }
    None
}

pub fn magnet_place(
    content: Content,
    context: &mut UseBlock<'_>,
    id: &str,
) -> Option<BlockUseResult> {
    if context.sneaking || !TAGS.get()?.contains("item", "create_new_age:magnet", id) {
        return None;
    }
    if !context.player.is_some_and(|player| player.may_build()) {
        return None;
    }
    let target = magnet_preview_target(content, context.world, context.position)?;
    // Use the host's actual placement path for collision, permission, events
    // and inventory semantics. The callback owns decrement on success.
    if !context.place_held_block(target, context.face) {
        return Some(BlockUseResult::Fail);
    }
    if !context.creative {
        context.stack.shrink(1);
    }
    Some(BlockUseResult::Success)
}

pub(crate) fn is_magnet(id: &str) -> bool {
    TAGS.get()
        .is_some_and(|tags| tags.contains("item", "create_new_age:magnet", id))
}

pub(crate) fn magnet_preview_target(content: Content, world: World<'_>, pos: Pos) -> Option<Pos> {
    let Kind::Coil(axis) = kind(content, world.entity_snapshot(pos)?.state)? else {
        return None;
    };
    let fluid = *FLUID_WORLD.get()?;
    magnet_target(
        pos,
        axis,
        crate::config::get().max_coils,
        |pos| match kind(content, world.entity_snapshot(pos)?.state)? {
            Kind::Coil(axis) => Some(axis),
            _ => None,
        },
        |pos| {
            fluid
                .inspect(world, pos)
                .is_some_and(|cell| cell.replaceable)
        },
    )
}

pub fn register(
    content: Content,
    registry: &mut Registry<'_>,
    placement: Place,
) -> Result<(), RegistrationError> {
    let states = [1, 0, 2].map(|axis| {
        let (properties, x, y) = match axis {
            0 => ("axis=x", 90, 90),
            2 => ("axis=z", 90, 180),
            _ => ("axis=y", 0, 0),
        };
        State {
            properties,
            physical: "minecraft:iron_block",
            model: "",
            rotating_model: "create_new_age:block/generator_coil/native",
            x,
            y,
            orientation: orientation(axis),
            shape: &[],
        }
    });
    content.add_block(
        registry,
        &Block {
            id: COIL,
            display_name: "Generator Coil",
            entity: COIL,
            item_model: "create_new_age:item/generator_coil_native",
            states: &states,
        },
        Some(placement),
    )?;
    content.set_block_material(
        registry,
        COIL,
        &BlockMaterial {
            template: "minecraft:iron_block",
            hardness: Some(2.),
            map_color: None,
        },
    )?;
    let props = FACES.map(|face| format!("facing={face}"));
    let brush_states: Vec<_> = props
        .iter()
        .enumerate()
        .map(|(i, properties)| {
            let (x, y) = ROTATIONS[i];
            State {
                properties,
                physical: "minecraft:iron_block",
                model: "create_new_age:block/carbon_brushes/base",
                rotating_model: "create_new_age:block/carbon_brushes/native_rotor",
                x,
                y,
                orientation: orientation(face_axis(i as u8)),
                shape: &[],
            }
        })
        .collect();
    content.add_block(
        registry,
        &Block {
            id: BRUSH,
            display_name: "Carbon Brushes",
            entity: BRUSH,
            item_model: "create_new_age:item/carbon_brushes",
            states: &brush_states,
        },
        Some(placement),
    )?;
    content.set_block_material(
        registry,
        BRUSH,
        &BlockMaterial {
            template: "minecraft:iron_block",
            hardness: Some(2.5),
            map_color: None,
        },
    )
}

pub(crate) fn incoming_shaft(context: &Placement<'_>, kinetics: Kinetics, face: u8) -> bool {
    kinetics.shaft_faces(context.world, relative(context.position, face)) & (1 << (face ^ 1)) != 0
}

pub(crate) fn preferred(context: &Placement<'_>, kinetics: Kinetics) -> Option<u8> {
    let mut found = None;
    for face in 0..6 {
        if !incoming_shaft(context, kinetics, face) {
            continue;
        }
        if found.is_some_and(|f| face_axis(f) != face_axis(face)) {
            return None;
        }
        found = Some(face);
    }
    found
}

pub(crate) fn look_face(yaw: f32, pitch: f32) -> u8 {
    let (yaw, pitch) = (yaw.to_radians(), pitch.to_radians());
    let (x, y, z) = (
        -yaw.sin() * pitch.cos(),
        -pitch.sin(),
        yaw.cos() * pitch.cos(),
    );
    if x.abs() > z.abs() && x.abs() > y.abs() {
        if x > 0. { 5 } else { 4 }
    } else if z.abs() > y.abs() {
        if z > 0. { 3 } else { 2 }
    } else if y > 0. {
        1
    } else {
        0
    }
}

pub fn place(content: Content, context: Placement<'_>) -> Option<u32> {
    let kinetics = *KINETICS.get()?;
    let look = look_face(context.yaw, context.pitch);
    match kind(content, context.state)? {
        Kind::Coil(_) => {
            let axis = match (preferred(&context, kinetics), context.sneak) {
                (Some(face), false) => face_axis(face),
                (Some(_), true) => face_axis(context.face),
                _ => face_axis(look),
            };
            content.state(&format!("{COIL}[axis={}]", AXES[usize::from(axis)]))
        }
        Kind::Brush(_) => {
            let face = crate::release_stress::CARBON_BRUSHES_PLACEMENT.facing(
                look,
                context.sneak,
                |face| incoming_shaft(&context, kinetics, face),
            );
            content.state(&format!("{BRUSH}[facing={}]", FACES[usize::from(face)]))
        }
    }
}

fn strength(tags: Tags, id: &str) -> f32 {
    if !tags.contains("block", "create_new_age:magnet", id) {
        return 0.;
    }
    match id {
        "create_new_age:magnetite_block" => 1.,
        "create_new_age:redstone_magnet" => 2.,
        "create_new_age:layered_magnet" => 4.,
        "create_new_age:fluxuated_magnetite" => 8.,
        "create_new_age:netherite_magnet" => 24.,
        _ => tags
            .memberships("block", id)
            .unwrap_or_default()
            .iter()
            .find_map(|tag| {
                tag.strip_prefix("create_new_age:magnet/force_")?
                    .parse::<i32>()
                    .ok()
            })
            .unwrap_or_default() as f32,
    }
}

fn coil_stress(content: Content, world: World<'_>, pos: Pos, axis: u8) -> f32 {
    let axis = magnet_axis(axis);
    let positions = magnet_offsets(axis).map(|delta| offset(pos, delta));
    let mut states = [content::UNLOADED_STATE; 12];
    world.read(&positions, &mut states);
    let tags = *TAGS.get().expect("tags required");
    let strengths = states.map(|state| {
        content.describe_state(state).map_or(0., |s| {
            let id = s.split_once('[').map_or(s.as_str(), |(id, _)| id);
            strength(tags, id)
        })
    });
    stress_with_magnets(BASE_STRESS, strengths)
}

type Tag = HashMap<String, Value>;

pub(crate) fn tooltip_coil_stress(
    world: World<'_>,
    pos: Pos,
    incarnation: u64,
) -> Option<(f32, f32)> {
    let worlds = WORLDS.lock().unwrap_or_else(PoisonError::into_inner);
    let machine = worlds.get(&world.id())?.get(&pos)?;
    (machine.incarnation == incarnation && matches!(machine.kind, Kind::Coil(_)))
        .then_some((BASE_STRESS, machine.stress))
}

struct Machine {
    kind: Kind,
    incarnation: u64,
    registered: bool,
    restore: bool,
    stress: f32,
    next_scan: u64,
    verified_tick: Option<u64>,
    coil: GeneratorCoil,
    last_output: i32,
    brush_energy: i64,
}

impl Machine {
    fn new(kind: Kind, incarnation: u64, tag: &Tag, restore: bool, stress: f32, time: u64) -> Self {
        Self {
            kind,
            incarnation,
            registered: false,
            restore,
            stress,
            next_scan: time + 20,
            verified_tick: None,
            coil: GeneratorCoil::default(),
            last_output: match tag.get("lastOutput") {
                Some(Value::Int(v)) => *v,
                _ => 0,
            },
            brush_energy: 0,
        }
    }
}

fn reconcile(
    content: Content,
    kinetics: Kinetics,
    world: World<'_>,
    time: u64,
    machines: &mut HashMap<Pos, Machine>,
    event: &ContentEvent,
) {
    if !matches!(
        event.reason,
        content::STATE_CHANGED | content::MOVED_STATE_CHANGED | content::LOADED | content::UNLOADED
    ) {
        return;
    }
    if !machines.contains_key(&event.position) && !is_machine(content, event.state) {
        return;
    }
    let pos = event.position;
    if event.reason == content::UNLOADED {
        if machines.remove(&pos).is_some() {
            kinetics.unload(world, pos);
        }
        return;
    }
    let Some(snapshot) = world.entity_snapshot(pos) else {
        if machines.remove(&pos).is_some() {
            kinetics.remove(world, pos);
        }
        return;
    };
    let Some(kind) = kind(content, snapshot.state) else {
        if machines.remove(&pos).is_some() {
            kinetics.remove(world, pos);
        }
        return;
    };
    if let Some(current) = machines.get_mut(&pos) {
        if current.incarnation == snapshot.incarnation
            && current.kind.axis() == kind.axis()
            && matches!(current.kind, Kind::Coil(_)) == matches!(kind, Kind::Coil(_))
        {
            current.kind = kind;
            return;
        }
        kinetics.remove(world, pos);
    }
    let tag = fastnbt::from_bytes::<Tag>(&snapshot.nbt).unwrap_or_default();
    let stress = match kind {
        Kind::Coil(axis) => coil_stress(content, world, pos, axis),
        Kind::Brush(_) => 0.,
    };
    machines.insert(
        pos,
        Machine::new(
            kind,
            snapshot.incarnation,
            &tag,
            event.reason == content::LOADED,
            stress,
            time,
        ),
    );
}

// Cached sampling rejects stale entries cheaply, but kinetic registration can
// change other cells before a brush claims their generated energy.
fn coil_claim_is_current(
    machine: &Machine,
    axis: u8,
    time: u64,
    observe: impl FnOnce() -> Option<(u64, Kind)>,
) -> bool {
    machine.kind == Kind::Coil(axis)
        && machine.registered
        && machine.verified_tick == Some(time)
        && observe() == Some((machine.incarnation, machine.kind))
}

fn claim_output(
    content: Content,
    world: World<'_>,
    pos: Pos,
    brush: &Machine,
    output: i32,
) -> bool {
    let Some(before) = world.entity_snapshot(pos).filter(|before| {
        before.incarnation == brush.incarnation && kind(content, before.state) == Some(brush.kind)
    }) else {
        return false;
    };
    let Ok(mut data) = fastnbt::from_bytes::<Tag>(&before.nbt) else {
        return false;
    };
    if data.get("lastOutput") == Some(&Value::Int(output)) {
        return true;
    }
    data.insert("lastOutput".into(), Value::Int(output));
    fastnbt::to_bytes(&data).is_ok_and(|after| world.compare_entity(pos, &before, &after))
}

fn apply_brush_claim(
    machines: &mut HashMap<Pos, Machine>,
    pos: Pos,
    claims: Vec<Pos>,
    stored: i64,
    output: i32,
    accept: impl FnOnce(&Machine, i32) -> bool,
) -> bool {
    let Some(brush) = machines.get(&pos) else {
        return false;
    };
    if !accept(brush, output) {
        return false;
    }
    for coil_pos in claims {
        if let Some(coil) = machines.get_mut(&coil_pos) {
            coil.coil.take_generated_energy();
        }
    }
    let brush = machines.get_mut(&pos).expect("brush still loaded");
    brush.brush_energy = stored;
    brush.last_output = output;
    true
}

pub fn tick(content: Content, world: World<'_>, time: u64, events: &[ContentEvent]) {
    if events.is_empty() && !HAS_WORLDS.load(Ordering::Acquire) {
        return;
    }
    let Some(&kinetics) = KINETICS.get() else {
        return;
    };
    let mut worlds = WORLDS.lock().unwrap_or_else(PoisonError::into_inner);
    let machines = worlds.entry(world.id()).or_default();
    for event in events {
        reconcile(content, kinetics, world, time, machines, event);
    }
    let mut brushes = Vec::new();
    for (&pos, machine) in machines.iter_mut() {
        if !world.entity_snapshot(pos).is_some_and(|current| {
            current.incarnation == machine.incarnation
                && kind(content, current.state) == Some(machine.kind)
        }) {
            // A previous sample is not a source for this tick. Invalidate it
            // before checking any brush. Events reattach the replacement.
            machine.verified_tick = None;
            machine.coil.take_generated_energy();
            continue;
        }
        machine.verified_tick = Some(time);
        if !machine.registered {
            machine.registered = kinetics.register(
                world,
                pos,
                machine.kind.drive(machine.stress),
                machine.restore,
            );
            if !machine.registered {
                continue;
            }
            machine.restore = false;
        }
        match machine.kind {
            Kind::Coil(axis) => {
                if time >= machine.next_scan {
                    machine.next_scan = time + 20;
                    let stress = coil_stress(content, world, pos, axis);
                    if stress != machine.stress
                        && kinetics.update(world, pos, machine.kind.drive(stress))
                    {
                        machine.stress = stress;
                    }
                }
                let rpm = kinetics.read(world, pos).map_or(0., |r| r.rpm);
                machine.coil.tick(
                    BASE_STRESS,
                    machine.stress,
                    rpm,
                    crate::config::get().su_to_energy,
                );
            }
            Kind::Brush(face) => brushes.push((pos, face)),
        }
    }
    // Stable ordering makes multiple brushes claiming one coil deterministic;
    // the generated buffer itself is taken exactly once.
    brushes.sort_unstable_by_key(|(p, _)| (p.x, p.y, p.z));
    for &(pos, face) in &brushes {
        let Some(brush) = machines.get(&pos) else {
            continue;
        };
        let capacity = i64::from(brush.last_output).max(0) * 20;
        let mut stored = brush.brush_energy.min(capacity);
        let mut output = 0_i32;
        let mut claims = Vec::new();
        let mut left = crate::config::get().max_coils;
        for direction in [face, face ^ 1] {
            let mut next = pos;
            while left > 0 {
                next = relative(next, direction);
                let Some(coil) = machines.get(&next).filter(|m| {
                    coil_claim_is_current(m, face_axis(direction), time, || {
                        let current = world.entity_snapshot(next)?;
                        Some((current.incarnation, kind(content, current.state)?))
                    })
                }) else {
                    break;
                };
                let generated = coil.coil.available_energy();
                claims.push(next);
                output = output.wrapping_add(generated);
                stored = (stored + i64::from(generated.max(0))).min(capacity);
                left -= 1;
            }
        }
        // The temporary generator samples remain claimable if this brush
        // disappeared or its saved output was refused. The next live brush
        // may still collect them in the same tick.
        apply_brush_claim(machines, pos, claims, stored, output, |brush, output| {
            claim_output(content, world, pos, brush, output)
        });
    }
    let active_brushes: Vec<Pos> = brushes
        .into_iter()
        .filter_map(|(pos, _)| {
            machines
                .get(&pos)
                .filter(|m| m.brush_energy > 0)
                .map(|_| pos)
        })
        .collect();
    HAS_WORLDS.store(
        worlds.values().any(|entries| !entries.is_empty()),
        Ordering::Release,
    );
    // Foreign callbacks must never run under the producer-cache mutex.
    drop(worlds);
    for &pos in &active_brushes {
        push_brush(content, world, pos);
    }
    // NetworkTicker pulls from extraction-capable supporting blocks after
    // normal generation/push. Reuse the same per-tick wire budgets.
    for pos in active_brushes {
        for (direction, facing) in FACES.into_iter().enumerate() {
            let available = extract_brush(content, world, pos, i64::MAX, true);
            if available <= 0 {
                break;
            }
            let connector = relative(pos, direction as u8);
            if crate::wiring::pulls_from(world, connector, facing) {
                deliver_brush(content, world, pos, available, |amount| {
                    crate::wiring::accept_energy(world, connector, amount)
                });
            }
        }
    }
}

/// Reserve from the temporary producer store before committing to a target.
/// Refund the unaccepted part to the same brush incarnation.
pub(crate) fn deliver_brush(
    content: Content,
    world: World<'_>,
    source: Pos,
    amount: i64,
    accept: impl FnOnce(i64) -> i64,
) -> i64 {
    let Some(snapshot) = world
        .entity_snapshot(source)
        .filter(|s| is_brush(content, s.state))
    else {
        return 0;
    };
    let reserved = extract_brush_incarnation(world, source, snapshot.incarnation, amount, false);
    if reserved <= 0 {
        return 0;
    }
    let moved = accept(reserved).clamp(0, reserved);
    if moved == reserved {
        return moved;
    }
    if !world
        .entity_snapshot(source)
        .is_some_and(|s| s.incarnation == snapshot.incarnation && is_brush(content, s.state))
    {
        moddedmc_api::error("New Age brush energy reservation refund failed");
        return moved;
    }
    let mut worlds = WORLDS.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(brush) = worlds
        .get_mut(&world.id())
        .and_then(|m| m.get_mut(&source))
        .filter(|m| m.incarnation == snapshot.incarnation && matches!(m.kind, Kind::Brush(_)))
    {
        brush.brush_energy = brush.brush_energy.saturating_add(reserved - moved);
    } else {
        moddedmc_api::error("New Age brush energy reservation refund failed");
    }
    moved
}

fn push_brush(content: Content, world: World<'_>, source: Pos) {
    let original = extract_brush(content, world, source, i64::MAX, true);
    if original <= 0 {
        return;
    }
    let Some(service) = crate::stationary::service() else {
        return;
    };
    // ESL EnergyHelper.insertToSurrounding enumerates storage capabilities
    // in Direction.values order. Preserve that share calculation even for
    // a storage endpoint which cannot receive.
    let positions = OFFSETS.map(|delta| offset(source, delta));
    let mut states = [content::UNLOADED_STATE; 6];
    if !world.read(&positions, &mut states) {
        return;
    }
    let receivers: Vec<_> = positions
        .into_iter()
        .zip(states)
        .enumerate()
        .filter_map(|(i, (pos, state))| {
            let local = crate::wiring::has_energy_storage(state) || is_brush(content, state);
            let face = i as u8 ^ 1;
            (local || service.access(world, pos, face) != 0).then_some((pos, face, local))
        })
        .collect();
    for (index, &(target, face, local)) in receivers.iter().enumerate() {
        let offered = original / (receivers.len() - index) as i64;
        deliver_brush(content, world, source, offered, |amount| {
            if local {
                crate::wiring::accept_energy(world, target, amount)
            } else {
                service.transfer(world, target, face, amount, true, false)
            }
        });
    }
}

#[cfg(test)]
mod claim_tests {
    use super::*;

    #[test]
    fn coil_claim_requires_current_identity_after_verified_sample() {
        let mut coil = Machine::new(Kind::Coil(0), 17, &Tag::new(), false, 0.0, 0);
        coil.registered = true;
        coil.verified_tick = Some(7);
        let current = || Some((17, Kind::Coil(0)));
        assert!(coil_claim_is_current(&coil, 0, 7, current));
        for observed in [
            None,
            Some((18, Kind::Coil(0))),
            Some((17, Kind::Coil(1))),
            Some((17, Kind::Brush(0))),
        ] {
            assert!(!coil_claim_is_current(&coil, 0, 7, || observed));
        }

        let queried = std::cell::Cell::new(false);
        let observe = || {
            queried.set(true);
            current()
        };
        assert!(!coil_claim_is_current(&coil, 1, 7, observe));
        assert!(!coil_claim_is_current(&coil, 0, 8, observe));
        coil.verified_tick = None;
        assert!(!coil_claim_is_current(&coil, 0, 7, observe));
        coil.verified_tick = Some(7);
        coil.registered = false;
        assert!(!coil_claim_is_current(&coil, 0, 7, observe));
        assert!(!queried.get());
    }

    #[test]
    fn refused_brush_does_not_take_shared_coil_or_change_its_own_reserve() {
        let left = Pos { x: 0, y: 150, z: 0 };
        let center = left.offset(1, 0, 0);
        let right = left.offset(2, 0, 0);
        let tag = Tag::new();
        let mut machines = HashMap::from([
            (left, Machine::new(Kind::Brush(5), 91, &tag, false, 0., 0)),
            (center, Machine::new(Kind::Coil(0), 92, &tag, false, 48., 0)),
            (right, Machine::new(Kind::Brush(4), 93, &tag, false, 0., 0)),
        ]);
        let coil = &mut machines.get_mut(&center).unwrap().coil;
        coil.tick(24., 48., 64., 0.03);
        let generated = coil.available_energy();
        assert_eq!(generated, 46);
        assert!(!apply_brush_claim(
            &mut machines,
            left,
            vec![center],
            10,
            generated,
            |_, _| false
        ));
        assert_eq!(machines[&center].coil.available_energy(), generated);
        assert_eq!(machines[&left].last_output, 0);
        assert_eq!(machines[&left].brush_energy, 0);
        assert!(apply_brush_claim(
            &mut machines,
            right,
            vec![center],
            10,
            generated,
            |brush, output| { brush.incarnation == 93 && output == generated }
        ));
        assert_eq!(machines[&center].coil.available_energy(), 0);
        assert_eq!(machines[&right].last_output, generated);
        assert_eq!(machines[&right].brush_energy, 10);
    }
}
