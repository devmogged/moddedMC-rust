//! Create's Smart Fluid Pipe blocks and their fluid filter slot.

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{self, Block, BlockMaterial, Content, ContentEvent, ShapeBox, State, World},
    effects::SOUND_BLOCKS,
    interaction::{BlockUseResult, UseBlock},
    stacks::ItemDisplay,
};

use super::{pipe_connection::FluidStack, pipe_states::OpenFaces, smart_tank};
use crate::{
    AXES, DIRECTIONS, EFFECTS, WRENCH,
    belt_inventory::{self, TransportedItemStack},
    contraption::{PaletteEntry, StructureTransform},
    directed_detector::orientation,
    filtering::{self, Filter},
    kinetics::{face_axis, positive},
    nearest_looking_direction,
    processing_recipes::item_id,
};

pub(crate) const ID: &str = "create:smart_fluid_pipe";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mount {
    Floor,
    Wall,
    Ceiling,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PipeState {
    mount: Mount,
    facing: u8,
    wet: bool,
}

impl PipeState {
    pub(super) fn properties(self) -> String {
        let face = match self.mount {
            Mount::Floor => "floor",
            Mount::Wall => "wall",
            Mount::Ceiling => "ceiling",
        };
        let facing = DIRECTIONS[usize::from(self.facing)];
        format!("face={face},facing={facing},waterlogged={}", self.wet)
    }

    pub(super) fn axis(self) -> u8 {
        if self.mount == Mount::Wall {
            1
        } else {
            face_axis(self.facing)
        }
    }

    pub(super) fn placed(yaw: f32, look: u8, connected: OpenFaces, wet: bool) -> Self {
        let horizontal = nearest_looking_direction(yaw, 0.0);
        let (mut mount, mut facing) = match look {
            0 => (Mount::Floor, horizontal),
            1 => (Mount::Ceiling, horizontal),
            _ => (Mount::Wall, look ^ 1),
        };

        let mut axes = connected
            .iter()
            .enumerate()
            .filter(|&(_, open)| *open)
            .map(|(face, _)| face_axis(face as u8));
        if let Some(axis) = axes.next()
            && axes.all(|other| other == axis)
        {
            if axis == 1 {
                mount = Mount::Wall;
                facing ^= 1;
            } else {
                if mount == Mount::Wall {
                    mount = Mount::Floor;
                }
                let (sin, cos) = yaw.to_radians().sin_cos();
                facing = match axis {
                    0 if sin > 0.0 => 4,
                    0 => 5,
                    _ if cos < 0.0 => 2,
                    _ => 3,
                };
            }
        }
        Self { mount, facing, wet }
    }

    fn from_entry(entry: &PaletteEntry) -> Option<Self> {
        if entry.name != ID {
            return None;
        }
        let mount = match entry.properties.get("face")?.as_str() {
            "floor" => Mount::Floor,
            "wall" => Mount::Wall,
            "ceiling" => Mount::Ceiling,
            _ => return None,
        };
        let facing = entry.properties.get("facing")?;
        let facing = DIRECTIONS[2..].iter().position(|name| *name == facing)? as u8 + 2;
        let wet = entry.properties.get("waterlogged")?.as_str() == "true";
        Some(Self { mount, facing, wet })
    }

    fn yaw(self) -> i16 {
        match self.facing {
            2 => 180,
            4 => 90,
            5 => 270,
            _ => 0,
        }
    }

    fn shape(self) -> [ShapeBox; 6] {
        let boxes: [([i16; 3], [i16; 3]); 6] = match self.mount {
            Mount::Floor => [
                ([4, 4, 0], [12, 12, 16]),
                ([3, 3, 3], [13, 13, 13]),
                ([5, 13, 3], [11, 14, 11]),
                ([5, 14, 4], [11, 15, 10]),
                ([5, 15, 5], [11, 16, 9]),
                ([5, 16, 6], [11, 17, 8]),
            ],
            Mount::Wall => [
                ([4, 0, 4], [12, 16, 12]),
                ([3, 3, 3], [13, 13, 13]),
                ([5, 5, 13], [11, 13, 14]),
                ([5, 6, 14], [11, 12, 15]),
                ([5, 7, 15], [11, 11, 16]),
                ([5, 8, 16], [11, 10, 17]),
            ],
            Mount::Ceiling => [
                ([4, 4, 0], [12, 12, 16]),
                ([3, 3, 3], [13, 13, 13]),
                ([5, 2, 3], [11, 3, 11]),
                ([5, 1, 4], [11, 2, 10]),
                ([5, 0, 5], [11, 1, 9]),
                ([5, -1, 6], [11, 0, 8]),
            ],
        };
        boxes.map(|([x1, y1, z1], [x2, y2, z2])| {
            let (min, max) = match self.facing {
                2 => ([16 - x2, y1, 16 - z2], [16 - x1, y2, 16 - z1]),
                4 => ([16 - z2, y1, x1], [16 - z1, y2, x2]),
                5 => ([z1, y1, 16 - x2], [z2, y2, 16 - x1]),
                _ => ([x1, y1, z1], [x2, y2, z2]),
            };
            ShapeBox { min, max }
        })
    }

    fn model_angles(self) -> (i16, i16) {
        match self.mount {
            Mount::Floor => (0, self.yaw()),
            Mount::Wall => (270, self.yaw()),
            Mount::Ceiling => (180, (self.yaw() + 180) % 360),
        }
    }

    fn sample_pose(self, pos: [i32; 3], interpolation: i32) -> ItemDisplay {
        let offset = self.filter_offset();
        ItemDisplay {
            position: std::array::from_fn(|i| f64::from(pos[i]) + f64::from(offset[i])),
            rotation: orientation(
                if self.mount == Mount::Ceiling {
                    -45
                } else {
                    45
                },
                self.yaw() + if self.mount == Mount::Wall { 180 } else { 0 },
            ),
            scale: 0.25,
            context: 0,
            interpolation,
        }
    }

    fn filter_offset(self) -> [f32; 3] {
        let (y, z) = match self.mount {
            Mount::Floor => (15.45, 4.625),
            Mount::Wall => (11.4, 0.55),
            Mount::Ceiling => (0.55, 4.6),
        };
        let displacement = z / 16.0 - 0.5;
        let facing = self.facing ^ u8::from(self.mount == Mount::Wall);
        let (x, z) = match face_axis(facing) {
            0 => (
                if positive(facing) {
                    displacement
                } else {
                    -displacement
                },
                0.0,
            ),
            _ => (
                0.0,
                if positive(facing) {
                    displacement
                } else {
                    -displacement
                },
            ),
        };
        [0.5 + x, y / 16.0, 0.5 + z]
    }
}

pub(super) fn variants() -> impl Iterator<Item = PipeState> {
    [Mount::Floor, Mount::Wall, Mount::Ceiling]
        .into_iter()
        .flat_map(|mount| {
            [2, 3, 4, 5].into_iter().flat_map(move |facing| {
                [false, true].map(move |wet| PipeState { mount, facing, wet })
            })
        })
}

pub(crate) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let rows: Vec<_> = variants()
        .map(|pipe| {
            let axis = AXES[usize::from(pipe.axis())];
            (
                pipe.properties(),
                format!("minecraft:iron_chain[axis={axis},waterlogged={}]", pipe.wet),
                pipe.model_angles(),
                pipe.shape(),
            )
        })
        .collect();
    let states: Vec<_> = rows
        .iter()
        .map(|(properties, physical, (x, y), shape)| State {
            properties,
            physical,
            model: "create:block/smart_fluid_pipe/block",
            rotating_model: "",
            x: *x,
            y: *y,
            orientation: [0.0, 0.0, 0.0, 1.0],
            shape,
        })
        .collect();
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Smart Fluid Pipe",
            entity: ID,
            item_model: "create:item/smart_fluid_pipe",
            states: &states,
        },
        Some(crate::placed_state),
    )?;
    content.set_block_material(
        registry,
        ID,
        &BlockMaterial {
            template: "minecraft:copper_block",
            hardness: None,
            map_color: Some("terracotta_yellow"),
        },
    )
}

pub(crate) struct SmartPipe {
    state: PipeState,
    filter: Filter,
    dirty: bool,
    display: Option<TransportedItemStack>,
}

impl SmartPipe {
    fn load(world: World<'_>, pos: Pos, state: PipeState) -> Self {
        let filter = world
            .entity(pos)
            .and_then(|bytes| fastnbt::from_bytes(&bytes).ok())
            .unwrap_or_default();
        Self {
            state,
            filter,
            dirty: false,
            display: None,
        }
    }

    pub(super) fn event(
        pipes: &mut std::collections::HashMap<Pos, Self>,
        world: World<'_>,
        event: &ContentEvent,
        state: Option<PipeState>,
    ) {
        let pos = event.position;
        if let Some(state) = state.filter(|_| event.reason != content::UNLOADED) {
            pipes
                .entry(pos)
                .or_insert_with(|| Self::load(world, pos, state))
                .state = state;
        } else if let Some(pipe) = pipes.remove(&pos) {
            if let Some(display) = pipe.display {
                belt_inventory::remove_display(world, &display);
            }
            if event.reason == content::STATE_CHANGED {
                pipe.filter.drop_item(world, pos);
            }
        }
    }

    pub(super) fn can_pull(&self, fluid: &FluidStack) -> bool {
        fluid.is_empty() || self.filter.matches_fluid(fluid)
    }

    pub(super) fn configure(
        pipes: &mut std::collections::HashMap<Pos, Self>,
        context: &mut UseBlock<'_>,
        state: PipeState,
    ) -> BlockUseResult {
        let distance_squared: f32 = state
            .filter_offset()
            .into_iter()
            .zip(context.hit)
            .map(|(a, b)| (a - b).powi(2))
            .sum();
        if context.sneaking || distance_squared >= 0.255_f32.powi(2) {
            return BlockUseResult::Pass;
        }

        let bytes = context.stack.read();
        if context.with_item && bytes.is_none() {
            return BlockUseResult::TryEmptyHand;
        }
        let item = bytes
            .as_deref()
            .and_then(|bytes| fastnbt::from_bytes(bytes).ok());
        if matches!(
            item.as_ref().and_then(item_id),
            Some(WRENCH | crate::arm::ID | crate::clipboard::ID)
        ) {
            return BlockUseResult::Pass;
        }
        let pipe = pipes
            .entry(context.position)
            .or_insert_with(|| Self::load(context.world, context.position, state));
        if !pipe.filter.configure(context, item.as_ref(), 0.0, false) {
            return BlockUseResult::Pass;
        }
        pipe.dirty = true;
        if let Some(effects) = EFFECTS.get() {
            let center = [context.position.x, context.position.y, context.position.z]
                .map(|coordinate| f64::from(coordinate) + 0.5);
            effects.play_sound(
                context.world,
                center,
                "minecraft:entity.item_frame.add_item",
                SOUND_BLOCKS,
                0.25,
                0.1,
            );
        }
        BlockUseResult::Success
    }

    pub(super) fn tick(&mut self, world: World<'_>, pos: Pos) -> bool {
        let changed = self.dirty;
        if changed && let Some(mut tag) = smart_tank::read(world, pos) {
            if let Some(item) = &self.filter.stack {
                tag.insert("Filter".into(), item.clone());
            } else {
                tag.remove("Filter");
            }
            self.dirty = !smart_tank::write(world, pos, &tag);
        }
        if self.filter.stack.is_none() && self.display.is_none() {
            return changed;
        }
        let shown = self.state.sample_pose([pos.x, pos.y, pos.z], 0);
        filtering::render(world, self.filter.stack.as_ref(), &mut self.display, shown);
        changed
    }
}

pub(crate) fn support_face(entry: &PaletteEntry) -> Option<u8> {
    let state = PipeState::from_entry(entry)?;
    Some(match state.mount {
        Mount::Floor => 1,
        Mount::Ceiling => 0,
        Mount::Wall => state.facing,
    })
}

pub(crate) fn transform(
    entry: &PaletteEntry,
    rotation: StructureTransform,
) -> Option<PaletteEntry> {
    let mut state = PipeState::from_entry(entry)?;
    if rotation.axis == 1 {
        state.facing = rotation.rotate_face(state.facing);
    } else if state.mount != Mount::Wall || face_axis(state.facing) != rotation.axis {
        let axis_z = rotation.axis == 2;
        let forced = if axis_z { 4 } else { 3 };
        for _ in 0..(4 - rotation.quarter_turns()) % 4 {
            let facing = if state.mount == Mount::Ceiling {
                forced
            } else {
                forced ^ 1
            };
            state.mount = match state.mount {
                Mount::Wall if positive(state.facing) != axis_z => Mount::Floor,
                Mount::Wall => Mount::Ceiling,
                _ => Mount::Wall,
            };
            state.facing = facing;
        }
    }
    Some(PaletteEntry::parse(&format!(
        "{ID}[{}]",
        state.properties()
    )))
}

#[derive(Clone, Debug)]
pub(crate) struct MountedFilter {
    pos: [i32; 3],
    state: PipeState,
    sample: TransportedItemStack,
}

impl MountedFilter {
    pub(crate) fn capture(
        pos: [i32; 3],
        entry: &PaletteEntry,
        nbt: &filtering::Compound,
    ) -> Option<Self> {
        let state = PipeState::from_entry(entry)?;
        let sample = TransportedItemStack::new(nbt.get("Filter")?.clone());
        Some(Self { pos, state, sample })
    }

    pub(crate) fn show(
        &mut self,
        world: World<'_>,
        transform: StructureTransform,
        translation: [f32; 3],
        interpolation: i32,
    ) {
        if let Some(&displays) = crate::DISPLAYS.get() {
            let shown = transform
                .item_display(self.state.sample_pose(self.pos, interpolation), translation);
            belt_inventory::render_stack(world, displays, &mut self.sample, shown);
        }
    }

    pub(crate) fn clear(self, world: World<'_>) {
        belt_inventory::remove_display(world, &self.sample);
    }
}
