//! Create 6.0.10's Portable Fluid and Storage Interfaces.
mod motion;

use std::{
    collections::{HashMap, HashSet},
    f32::consts::FRAC_1_SQRT_2,
    sync::OnceLock,
};

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{self, Block, BlockUpdate, Content, ContentEvent, Placement, ShapeBox, State, World},
    services::create_mounted_energy::CollarProfile,
    stacks::ItemDisplay,
};

use crate::{
    CONTENT, DIRECTIONS, FACES, STONE,
    contraption::{PaletteEntry, StructureTransform},
    display_model::ModelDisplay,
    face_axis,
    kinetics::{Be, positive},
    nearest_looking_direction,
    release_display_parts::{
        portable_fluid_interface as fluid_parts, portable_storage_interface as storage_parts,
    },
};

pub(crate) const FLUID: &str = fluid_parts::BLOCK;
pub(crate) const STORAGE: &str = storage_parts::BLOCK;

pub(crate) fn collar_profile(state: u32) -> CollarProfile {
    Interface::from_state(state)
        .or_else(|| Interface::energy_from_state(state))
        .map_or(fluid_parts::MOTION, |port| port.kind.motion())
}

const ROTATIONS: [(i16, i16); 6] = [(180, 0), (0, 0), (90, 0), (90, 180), (90, 270), (90, 90)];

pub(crate) fn is_interface(id: &str) -> bool {
    Kind::by_id(id).is_some()
}

pub(crate) fn is_storage(state: u32) -> bool {
    Interface::from_state(state).is_some_and(|port| port.kind == Kind::Storage)
}

pub(crate) fn same_port(a: u32, b: u32) -> bool {
    Interface::from_state(a)
        .zip(Interface::from_state(b))
        .is_some_and(|(a, b)| a.kind == b.kind && a.face == b.face)
}

pub(crate) fn fluid_states(content: Content) -> impl Iterator<Item = u32> {
    Kind::all()
        .filter(|kind| *kind != Kind::Storage)
        .flat_map(Kind::variants)
        .filter_map(move |interface| interface.state(content))
}

/// The mounted tank family exposed by a fluid port.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum FluidPort {
    Standard,
    Addon(&'static str),
}

impl FluidPort {
    pub(crate) fn accepts(self, family: &str) -> bool {
        match self {
            Self::Standard => matches!(
                family,
                crate::fluids::tank_runtime::ID
                    | crate::fluids::tank_runtime::CREATIVE_ID
                    | crate::fluids::cei_lantern::ID
            ),
            Self::Addon(id) => family == id,
        }
    }
}

/// Actual stationary standard fluid port, connected by the current dock owner.
pub(crate) fn connected_standard_fluid(state: u32) -> bool {
    Interface::from_state(state).is_some_and(|port| port.kind == Kind::Fluid && port.connected)
}

pub(crate) fn fluid_port(state: u32) -> Option<FluidPort> {
    match Interface::from_state(state)?.kind {
        Kind::Storage | Kind::Energy(_) => None,
        Kind::Fluid => Some(FluidPort::Standard),
        Kind::Addon(id) => Some(FluidPort::Addon(
            crate::fluids::addon_tanks::portable().get(id)?,
        )),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Fluid,
    Storage,
    Addon(&'static str),
    Energy(&'static str),
}

impl Kind {
    fn motion(self) -> CollarProfile {
        match self {
            Self::Storage => storage_parts::MOTION,
            Self::Fluid | Self::Addon(_) => fluid_parts::MOTION,
            Self::Energy(id) => {
                crate::addon_mounted_energy::collar_profile(id).unwrap_or(storage_parts::MOTION)
            }
        }
    }

    fn all() -> impl Iterator<Item = Self> {
        [Self::Fluid, Self::Storage].into_iter().chain(
            crate::fluids::addon_tanks::portable()
                .keys()
                .map(|id| Self::Addon(id)),
        )
    }

    fn by_id(id: &str) -> Option<Self> {
        match id {
            FLUID => Some(Self::Fluid),
            STORAGE => Some(Self::Storage),
            _ => Some(Self::Addon(
                crate::fluids::addon_tanks::portable().get_key_value(id)?.0,
            )),
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::Fluid => FLUID,
            Self::Storage => STORAGE,
            Self::Addon(id) | Self::Energy(id) => id,
        }
    }

    fn visual_kind(id: &str) -> Option<Self> {
        Self::by_id(id).or_else(|| crate::addon_mounted_energy::interface_id(id).map(Self::Energy))
    }

    fn variants(self) -> impl Iterator<Item = Interface> {
        [false, true].into_iter().flat_map(move |connected| {
            (0..6).map(move |face| Interface {
                kind: self,
                face,
                connected,
            })
        })
    }
}

pub(crate) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let shapes: [[ShapeBox; 1]; 6] = std::array::from_fn(|face| {
        let axis = usize::from(face_axis(face as u8));
        let mut shape = ShapeBox {
            min: [0; 3],
            max: [16; 3],
        };
        if positive(face as u8) {
            shape.max[axis] = 14;
        } else {
            shape.min[axis] = 2;
        }
        [shape]
    });
    for (kind, name, physical, model, item_model) in [
        (
            Kind::Fluid,
            "Portable Fluid Interface",
            "minecraft:copper_block",
            "create:block/portable_fluid_interface/block",
            "create:item/portable_fluid_interface",
        ),
        (
            Kind::Storage,
            "Portable Storage Interface",
            STONE,
            "create:block/portable_storage_interface/block",
            "create:item/portable_storage_interface",
        ),
    ] {
        let id = kind.id();
        let properties: Vec<_> = kind.variants().map(Interface::properties).collect();
        let states: Vec<_> = kind
            .variants()
            .zip(&properties)
            .map(|(interface, properties)| {
                let face = usize::from(interface.face);
                let (x, y) = ROTATIONS[face];
                State {
                    properties,
                    physical,
                    model,
                    rotating_model: "",
                    x,
                    y,
                    orientation: [0.0, 0.0, 0.0, 1.0],
                    shape: &shapes[face],
                }
            })
            .collect();
        content.add_block(
            registry,
            &Block {
                id,
                display_name: name,
                entity: id,
                item_model,
                states: &states,
            },
            Some(crate::placed_state),
        )?;
        for (interface, properties) in kind.variants().zip(&properties) {
            content.set_comparator_output(
                registry,
                &format!("{id}[{properties}]"),
                if interface.connected { 15 } else { 0 },
            )?;
        }
    }
    Ok(())
}

pub(crate) fn placed(args: &Placement<'_>) -> Option<u32> {
    let interface = Interface::from_state(args.state)?;
    let look = nearest_looking_direction(args.yaw, args.pitch);
    let face = if args.sneak { look } else { look ^ 1 };
    Interface {
        face,
        connected: false,
        ..interface
    }
    .state(*CONTENT.get()?)
}

#[derive(Clone, Copy)]
struct Interface {
    kind: Kind,
    face: u8,
    connected: bool,
}

static STATES: OnceLock<HashMap<u32, Interface>> = OnceLock::new();

impl Interface {
    fn properties(self) -> String {
        let suffix = if self.connected {
            ",connected=true"
        } else {
            ""
        };
        format!("facing={}{suffix}", DIRECTIONS[usize::from(self.face)])
    }

    fn state(self, content: Content) -> Option<u32> {
        content.state(&format!("{}[{}]", self.kind.id(), self.properties()))
    }

    fn from_state(state: u32) -> Option<Self> {
        let content = CONTENT.get()?;
        STATES
            .get_or_init(|| {
                Kind::all()
                    .flat_map(Kind::variants)
                    .filter_map(|interface| Some((interface.state(*content)?, interface)))
                    .collect()
            })
            .get(&state)
            .copied()
    }

    fn energy_from_state(state: u32) -> Option<Self> {
        static ENERGY_STATES: OnceLock<HashMap<u32, Interface>> = OnceLock::new();
        ENERGY_STATES
            .get_or_init(|| {
                let Some(&content) = CONTENT.get() else {
                    return HashMap::new();
                };
                crate::addon_mounted_energy::interface_ids()
                    .into_iter()
                    .flat_map(|id| {
                        (0..6).map(move |face| Interface {
                            kind: Kind::Energy(id),
                            face,
                            connected: false,
                        })
                    })
                    .filter_map(|interface| Some((interface.state(content)?, interface)))
                    .collect()
            })
            .get(&state)
            .copied()
    }

    fn rotation(self) -> [f32; 4] {
        let half = FRAC_1_SQRT_2;
        match self.face {
            0 => [1.0, 0.0, 0.0, 0.0],
            1 => [0.0, 0.0, 0.0, 1.0],
            2 => [0.0, half, -half, 0.0],
            3 => [half, 0.0, 0.0, half],
            4 => [0.5, -0.5, 0.5, 0.5],
            _ => [0.5, 0.5, -0.5, 0.5],
        }
    }
}

#[derive(Clone, Debug, Default)]
struct Parts {
    middle: ModelDisplay,
    top: ModelDisplay,
    stroke: motion::Stroke,
}

impl Parts {
    fn show_stationary(
        &mut self,
        world: World<'_>,
        pos: Pos,
        mut interface: Interface,
        target: Option<f64>,
    ) -> bool {
        let now = world.game_time();
        let (shown, pending) = self.stroke.stationary(now, target, interface.kind.motion());
        interface.connected = shown.powered;
        self.show(
            world,
            [pos.x, pos.y, pos.z],
            interface,
            shown.distance,
            1,
            |part| part,
        );
        pending
    }

    fn show(
        &mut self,
        world: World<'_>,
        local: [i32; 3],
        interface: Interface,
        extension: f64,
        interpolation: i32,
        transform: impl Fn(ItemDisplay) -> ItemDisplay,
    ) {
        let addon_path;
        let addon_middle;
        let addon_top;
        let (middle, top) = match (interface.kind, interface.connected) {
            (Kind::Addon(id) | Kind::Energy(id), connected) => {
                let Some((owner, path)) = id.split_once(':') else {
                    return;
                };
                addon_path = format!("{owner}:moddedmc/parts/{path}");
                let suffix = if connected {
                    "middle_powered"
                } else {
                    "middle"
                };
                addon_middle = format!("{addon_path}/{suffix}");
                addon_top = format!("{addon_path}/top");
                (addon_middle.as_str(), addon_top.as_str())
            }
            (Kind::Fluid, true) => (fluid_parts::MIDDLE_POWERED, fluid_parts::TOP),
            (Kind::Fluid, false) => (fluid_parts::MIDDLE, fluid_parts::TOP),
            (Kind::Storage, true) => (storage_parts::MIDDLE_POWERED, storage_parts::TOP),
            (Kind::Storage, false) => (storage_parts::MIDDLE, storage_parts::TOP),
        };
        let center = local.map(|value| f64::from(value) + 0.5);
        let direction = FACES[usize::from(interface.face)];
        let pose = |position| ItemDisplay {
            position,
            rotation: interface.rotation(),
            scale: 1.0,
            context: 0,
            interpolation,
        };
        let motion = interface.kind.motion();
        let shifted = |distance| {
            std::array::from_fn(|axis| center[axis] + distance * f64::from(direction[axis]))
        };
        self.middle.show(
            world,
            middle,
            &transform(pose(shifted(motion.offset + extension * motion.scale))),
        );
        self.top
            .show(world, top, &transform(pose(shifted(extension))));
    }

    fn clear(&mut self, world: World<'_>) {
        self.middle.clear(world);
        self.top.clear(world);
    }
}

#[derive(Default)]
pub(crate) struct Stationary {
    parts: HashMap<Pos, (Kind, Parts)>,
    animating: HashSet<Pos>,
    connected: HashMap<Pos, Connection>,
    energy_parts: HashMap<Pos, Parts>,
    energy_extensions: HashMap<Pos, f64>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Controller {
    Actuator(Pos),
    Train(i32),
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Connection {
    pub(crate) controller: Option<Controller>,
    pub(crate) extension: f64,
}

pub(crate) fn actuator_bodies(
    be: &mut Be,
) -> impl Iterator<Item = &mut crate::contraption::Blocks> {
    be.bearing
        .as_mut()
        .into_iter()
        .flat_map(|bearing| bearing.data.dock_bodies())
        .chain(
            be.piston
                .as_mut()
                .and_then(|piston| piston.mounted_blocks()),
        )
        .chain(
            be.pulley
                .as_mut()
                .and_then(|pulley| pulley.mounted_blocks()),
        )
        .chain(be.gantries.iter_mut().map(|gantry| gantry.mounted_blocks()))
}

/// Energy representations borrow the rendered position of a live paid dock only;
/// they do not publish a fluid controller or write a block state.
pub(crate) fn tick_energy_visuals(world: World<'_>, kinetics: &mut crate::kinetics::Kinetics) {
    if kinetics.portable_interfaces.energy_parts.is_empty() {
        return;
    }
    let Some(now) = world.game_time() else { return };
    let mut targets = HashMap::<Pos, Option<f64>>::new();
    let mut observe = |target, extension| {
        targets
            .entry(target)
            .and_modify(|current| *current = None)
            .or_insert(Some(extension));
    };
    for body in kinetics.bes.values_mut().flat_map(actuator_bodies) {
        for (target, extension) in body
            .docks
            .values()
            .filter_map(|dock| dock.energy_visual_target(world, now))
        {
            observe(target, extension);
        }
    }
    if crate::addon_bearings::visit_energy_visuals(world, now, observe).is_none() {
        return;
    }
    kinetics.portable_interfaces.sync_energy(
        world,
        targets
            .into_iter()
            .filter_map(|(target, extension)| Some((target, extension?)))
            .collect(),
    );
}

impl Stationary {
    pub(crate) fn has_loaded(&self) -> bool {
        !self.parts.is_empty()
    }

    pub(crate) fn storage_at(&self, pos: Pos) -> bool {
        self.parts
            .get(&pos)
            .is_some_and(|(kind, _)| *kind == Kind::Storage)
    }

    pub(crate) fn controller(&self, pos: Pos) -> Option<Controller> {
        self.connected.get(&pos)?.controller
    }

    pub(crate) fn event(&mut self, world: World<'_>, event: &ContentEvent) {
        if event.reason == content::NEIGHBOR_CHANGED {
            return;
        }
        let pos = event.position;
        self.energy_event(world, event);
        if event.reason != content::UNLOADED
            && let Some(interface) = Interface::from_state(event.state)
        {
            if event.reason == content::STATE_CHANGED
                && same_port(event.previous, event.state)
                && self.parts.contains_key(&pos)
            {
                return;
            }
            if event.reason == content::STATE_CHANGED && !same_port(event.previous, event.state) {
                // A new owner/facing is not the continuation of the old stroke.
                if let Some((_, mut retired)) = self.parts.remove(&pos) {
                    retired.clear(world);
                }
                self.connected.remove(&pos);
                self.animating.remove(&pos);
            }
            if event.reason == content::LOADED && interface.connected {
                self.connected.entry(pos).or_insert(Connection {
                    controller: None,
                    extension: 0.0,
                });
            }
            let (kind, parts) = self
                .parts
                .entry(pos)
                .or_insert_with(|| (interface.kind, Parts::default()));
            *kind = interface.kind;
            if parts.show_stationary(
                world,
                pos,
                interface,
                self.connected
                    .get(&pos)
                    .map(|connection| connection.extension),
            ) {
                self.animating.insert(pos);
            }
        } else {
            if let Some((_, mut parts)) = self.parts.remove(&pos) {
                parts.clear(world);
            }
            self.connected.remove(&pos);
            self.animating.remove(&pos);
        }
    }

    pub(crate) fn energy_event(&mut self, world: World<'_>, event: &ContentEvent) {
        let pos = event.position;
        if event.reason != content::UNLOADED
            && let Some(interface) = Interface::energy_from_state(event.state)
        {
            let extension = self.energy_extensions.get(&pos).copied();
            self.energy_parts
                .entry(pos)
                .or_default()
                .show_stationary(world, pos, interface, extension);
        } else if let Some(mut parts) = self.energy_parts.remove(&pos) {
            parts.clear(world);
            self.energy_extensions.remove(&pos);
        }
    }

    fn sync_energy(&mut self, world: World<'_>, next: HashMap<Pos, f64>) {
        for (&pos, parts) in &mut self.energy_parts {
            let extension = next.get(&pos);
            if extension == self.energy_extensions.get(&pos) && !parts.stroke.pending() {
                continue;
            }
            let Some(interface) = world
                .entity_snapshot(pos)
                .and_then(|snapshot| Interface::energy_from_state(snapshot.state))
            else {
                continue;
            };
            parts.show_stationary(world, pos, interface, extension.copied());
        }
        self.energy_extensions = next;
    }

    pub(crate) fn sync(&mut self, world: World<'_>, next: HashMap<Pos, Connection>) {
        let Some(&content) = CONTENT.get() else {
            return;
        };
        // Only live changes and previously moving displays get updates. The block
        // state and transport controller still reflect admission, not animation.
        let mut changed = std::mem::take(&mut self.animating);
        changed.extend(
            next.iter()
                .filter(|(pos, connection)| self.connected.get(pos) != Some(connection))
                .map(|(&pos, _)| pos),
        );
        changed.extend(self.connected.keys().filter(|pos| !next.contains_key(pos)));
        for pos in changed {
            let extension = next.get(&pos).map(|connection| connection.extension);
            let Some((_, parts)) = self.parts.get_mut(&pos) else {
                continue;
            };
            let Some(snapshot) = world.entity_snapshot(pos) else {
                continue;
            };
            let Some(mut interface) = Interface::from_state(snapshot.state) else {
                continue;
            };
            interface.connected = extension.is_some();
            if let Some(state) = interface.state(content)
                && state != snapshot.state
            {
                world.write(&[BlockUpdate {
                    position: pos,
                    state,
                    flags: content::UPDATE_ALL,
                }]);
            }
            if parts.show_stationary(world, pos, interface, extension) {
                self.animating.insert(pos);
            }
        }
        self.connected = next;
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Mounted {
    index: usize,
    local: [i32; 3],
    face: u8,
    kind: Kind,
    parts: Parts,
}

impl Mounted {
    pub(crate) fn capture(index: usize, local: [i32; 3], entry: &PaletteEntry) -> Option<Self> {
        Some(Self {
            index,
            local,
            face: entry.facing()?,
            kind: Kind::visual_kind(&entry.name)?,
            parts: Parts::default(),
        })
    }

    pub(crate) fn show(
        &mut self,
        world: World<'_>,
        transform: StructureTransform,
        translation: [f32; 3],
        interpolation: i32,
        blocks: &crate::contraption::Blocks,
    ) {
        let extension = world.game_time().and_then(|now| {
            let dock = blocks.docks.get(&self.index)?;
            match self.kind {
                Kind::Energy(_) => dock.energy_visual_target(world, now),
                _ => dock.native_target(world, now),
            }
            .map(|(_, extension)| extension)
        });
        // CAA's carried renderer chooses the middle model from its settled
        // animation, including a stable zero extension, not dock admission.
        // Leave every other native/add-on interface on its existing policy.
        let light_when_settled = matches!(
            self.kind,
            Kind::Energy("createaddition:portable_energy_interface")
        );
        let shown = self.parts.stroke.mounted(
            world.game_time(),
            extension,
            self.kind.motion(),
            light_when_settled,
        );
        self.parts.show(
            world,
            self.local,
            Interface {
                face: self.face,
                connected: shown.powered,
                kind: self.kind,
            },
            shown.distance,
            interpolation,
            |shown| transform.item_display(shown, translation),
        );
    }

    pub(crate) fn clear(&mut self, world: World<'_>) {
        self.parts.clear(world);
    }
}
