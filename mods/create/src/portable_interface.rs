//! Create 6.0.10's Portable Fluid Interface.

use std::{collections::HashMap, f32::consts::FRAC_1_SQRT_2, sync::OnceLock};

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{self, Block, BlockUpdate, Content, ContentEvent, Placement, ShapeBox, State, World},
    stacks::ItemDisplay,
};

use crate::{
    CONTENT, DIRECTIONS, FACES,
    contraption::{PaletteEntry, StructureTransform},
    display_model::ModelDisplay,
    face_axis,
    kinetics::positive,
    nearest_looking_direction,
};

pub(crate) const FLUID: &str = "create:portable_fluid_interface";

const ROTATIONS: [(i16, i16); 6] = [(180, 0), (0, 0), (90, 0), (90, 180), (90, 270), (90, 90)];

pub(crate) fn is_interface(id: &str) -> bool {
    id == FLUID
}

pub(crate) fn is_fluid(state: u32) -> bool {
    Interface::from_state(state).is_some()
}

pub(crate) fn same_port(a: u32, b: u32) -> bool {
    Interface::from_state(a)
        .zip(Interface::from_state(b))
        .is_some_and(|(a, b)| a.face == b.face)
}

pub(crate) fn fluid_states(content: Content) -> impl Iterator<Item = u32> {
    variants().filter_map(move |interface| interface.state(content))
}

fn variants() -> impl Iterator<Item = Interface> {
    [false, true]
        .into_iter()
        .flat_map(|connected| (0..6).map(move |face| Interface { face, connected }))
}

pub(crate) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let properties: Vec<_> = variants().map(Interface::properties).collect();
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
    let states: Vec<_> = variants()
        .zip(&properties)
        .map(|(interface, properties)| {
            let face = usize::from(interface.face);
            let (x, y) = ROTATIONS[face];
            State {
                properties,
                physical: "minecraft:copper_block",
                model: "create:block/portable_fluid_interface/block",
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
            id: FLUID,
            display_name: "Portable Fluid Interface",
            entity: FLUID,
            item_model: "create:item/portable_fluid_interface",
            states: &states,
        },
        Some(crate::placed_state),
    )?;
    for (interface, properties) in variants().zip(&properties) {
        content.set_comparator_output(
            registry,
            &format!("{FLUID}[{properties}]"),
            if interface.connected { 15 } else { 0 },
        )?;
    }
    Ok(())
}

pub(crate) fn placed(args: &Placement<'_>) -> Option<u32> {
    Interface::from_state(args.state)?;
    let look = nearest_looking_direction(args.yaw, args.pitch);
    let face = if args.sneak { look } else { look ^ 1 };
    Interface {
        face,
        connected: false,
    }
    .state(*CONTENT.get()?)
}

#[derive(Clone, Copy)]
struct Interface {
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
        content.state(&format!("{FLUID}[{}]", self.properties()))
    }

    fn from_state(state: u32) -> Option<Self> {
        let content = CONTENT.get()?;
        STATES
            .get_or_init(|| {
                variants()
                    .filter_map(|interface| Some((interface.state(*content)?, interface)))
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
}

impl Parts {
    fn show(
        &mut self,
        world: World<'_>,
        local: [i32; 3],
        interface: Interface,
        extension: f64,
        interpolation: i32,
        transform: impl Fn(ItemDisplay) -> ItemDisplay,
    ) {
        let middle = if interface.connected {
            "create:moddedmc/parts/portable_fluid_interface/middle_powered"
        } else {
            "create:moddedmc/parts/portable_fluid_interface/middle"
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
        let shifted = |distance| {
            std::array::from_fn(|axis| center[axis] + distance * f64::from(direction[axis]))
        };
        self.middle.show(
            world,
            middle,
            &transform(pose(shifted(0.375 + extension * 0.5))),
        );
        self.top.show(
            world,
            "create:moddedmc/parts/portable_fluid_interface/top",
            &transform(pose(shifted(extension))),
        );
    }

    fn clear(&mut self, world: World<'_>) {
        self.middle.clear(world);
        self.top.clear(world);
    }
}

#[derive(Default)]
pub(crate) struct Stationary {
    parts: HashMap<Pos, Parts>,
    connected: HashMap<Pos, f64>,
}

impl Stationary {
    pub(crate) fn has_loaded(&self) -> bool {
        !self.parts.is_empty()
    }

    pub(crate) fn event(&mut self, world: World<'_>, event: &ContentEvent) {
        if event.reason == content::NEIGHBOR_CHANGED {
            return;
        }
        let pos = event.position;
        if event.reason != content::UNLOADED
            && let Some(interface) = Interface::from_state(event.state)
        {
            if event.reason == content::STATE_CHANGED
                && same_port(event.previous, event.state)
                && self.parts.contains_key(&pos)
            {
                return;
            }
            if event.reason == content::LOADED && interface.connected {
                self.connected.entry(pos).or_insert(0.0);
            }
            self.parts.entry(pos).or_default().show(
                world,
                [pos.x, pos.y, pos.z],
                interface,
                self.connected.get(&pos).copied().unwrap_or(0.0),
                0,
                |shown| shown,
            );
        } else {
            if let Some(mut parts) = self.parts.remove(&pos) {
                parts.clear(world);
            }
            self.connected.remove(&pos);
        }
    }

    pub(crate) fn sync(&mut self, world: World<'_>, next: HashMap<Pos, f64>) {
        let Some(&content) = CONTENT.get() else {
            return;
        };
        for (pos, extension) in next
            .iter()
            .filter(|(pos, extension)| self.connected.get(pos) != Some(extension))
            .map(|(&pos, &extension)| (pos, Some(extension)))
            .chain(
                self.connected
                    .keys()
                    .filter(|pos| !next.contains_key(pos))
                    .map(|&pos| (pos, None)),
            )
        {
            let Some(parts) = self.parts.get_mut(&pos) else {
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
            parts.show(
                world,
                [pos.x, pos.y, pos.z],
                interface,
                extension.unwrap_or(0.0),
                4,
                |shown| shown,
            );
        }
        self.connected = next;
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Mounted {
    index: usize,
    local: [i32; 3],
    face: u8,
    parts: Parts,
}

impl Mounted {
    pub(crate) fn capture(index: usize, local: [i32; 3], entry: &PaletteEntry) -> Option<Self> {
        is_interface(&entry.name).then_some(())?;
        Some(Self {
            index,
            local,
            face: entry.facing()?,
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
            blocks
                .docks
                .get(&self.index)?
                .fluid_target(world, now)
                .map(|(_, extension)| extension)
        });
        self.parts.show(
            world,
            self.local,
            Interface {
                face: self.face,
                connected: extension.is_some(),
            },
            extension.unwrap_or(0.0),
            interpolation,
            |shown| transform.item_display(shown, translation),
        );
    }

    pub(crate) fn clear(&mut self, world: World<'_>) {
        self.parts.clear(world);
    }
}
