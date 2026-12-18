use std::sync::OnceLock;

use moddedmc_api::{
    RegistrationError, Registry,
    abi::{Pos, UNLOADED_STATE},
    block_physics::BlockPhysics,
    content::{Block, BlockMaterial, Content, NeighborShape, Placement, ShapeBox, State, World},
};

const ID: &str = "alexscaves:galena_spire";
const WATER: &str = "minecraft:water";
const STATES: usize = 16;
const STRENGTH: f32 = 1.5;
static STATE_IDS: OnceLock<[u32; STATES]> = OnceLock::new();

#[derive(Clone, Copy)]
struct SpireState {
    down: bool,
    waterlogged: bool,
    shape: usize,
}

impl SpireState {
    fn from_index(index: usize) -> Self {
        Self {
            down: index >= 8,
            waterlogged: index & 4 != 0,
            shape: index & 3,
        }
    }

    fn index(self) -> usize {
        usize::from(self.down) * 8 + usize::from(self.waterlogged) * 4 + self.shape
    }

    fn properties(self) -> String {
        format!(
            "down={},shape={},waterlogged={}",
            self.down, self.shape, self.waterlogged
        )
    }

    fn bounds(self) -> ShapeBox {
        let (inset, min_y, max_y) = match self.shape {
            0 => (2, 0, 16),
            1 | 2 => (4, 0, 16),
            _ if self.down => (6, 9, 16),
            _ => (6, 0, 9),
        };
        ShapeBox {
            min: [inset, min_y, inset],
            max: [16 - inset, max_y, 16 - inset],
        }
    }

    fn adjacent(self, pos: Pos) -> [Pos; 2] {
        let direction = if self.down { -1 } else { 1 };
        [
            Pos {
                y: pos.y + direction,
                ..pos
            },
            Pos {
                y: pos.y - direction,
                ..pos
            },
        ]
    }
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    const DEFAULT: usize = 3;
    let descriptors: Vec<_> = std::iter::once(DEFAULT)
        .chain((0..STATES).filter(|&index| index != DEFAULT))
        .map(SpireState::from_index)
        .map(|state| {
            (
                state.properties(),
                format!(
                    "minecraft:iron_chain[axis=y,waterlogged={}]",
                    state.waterlogged
                ),
                format!("alexscaves:block/galena_spire_{}", state.shape),
                if state.down { 180 } else { 0 },
                [state.bounds()],
            )
        })
        .collect();
    let states: Vec<_> = descriptors
        .iter()
        .map(|(properties, physical, model, x, shape)| State {
            properties,
            physical,
            model,
            rotating_model: "",
            x: *x,
            y: 0,
            orientation: [0.0, 0.0, 0.0, 1.0],
            shape,
        })
        .collect();
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Galena Spire",
            entity: "",
            item_model: "alexscaves:item/galena_spire",
            states: &states,
        },
        Some(crate::place),
    )?;
    content.set_block_entityless(registry, ID)?;
    content.skip_tick_events(registry, ID)?;
    content.set_block_material(
        registry,
        ID,
        &BlockMaterial {
            template: "minecraft:cake",
            hardness: None,
            map_color: Some("color_purple"),
        },
    )?;
    physics.set(
        registry,
        ID,
        STRENGTH,
        STRENGTH,
        false,
        "minecraft:deepslate",
    )
}

fn ids() -> Option<&'static [u32; STATES]> {
    let content = *crate::CONTENT.get()?;
    Some(STATE_IDS.get_or_init(|| {
        std::array::from_fn(|index| {
            let state = SpireState::from_index(index);
            content
                .state(&format!("{ID}[{}]", state.properties()))
                .unwrap_or(UNLOADED_STATE)
        })
    }))
}

fn decode(id: u32) -> Option<SpireState> {
    if id == UNLOADED_STATE {
        return None;
    }
    ids()?
        .iter()
        .position(|&state| state == id)
        .map(SpireState::from_index)
}

fn encode(state: SpireState) -> Option<u32> {
    let id = ids()?[state.index()];
    (id != UNLOADED_STATE).then_some(id)
}

fn shape_at_end(tip: u32, support: u32, down: bool) -> usize {
    if let Some(front) = decode(tip).filter(|front| front.down == down) {
        return match front.shape {
            0 | 1 if !down && decode(support).is_none() => 0,
            0 | 1 => 1,
            next => next - 1,
        };
    }
    if crate::tesla_bulb::handles_state(tip) {
        2
    } else {
        3
    }
}

pub(crate) fn state(down: bool, waterlogged: bool, shape: usize) -> Option<u32> {
    encode(SpireState {
        down,
        waterlogged,
        shape,
    })
}

pub(crate) fn handles_state(state: u32) -> bool {
    decode(state).is_some()
}

pub(crate) fn place(placement: Placement<'_>) -> Option<u32> {
    let mut spire = SpireState {
        // The placement face points back toward the clicked block.
        down: placement.face == 1,
        waterlogged: placement.world.fluid_id(placement.position)?.as_str() == WATER,
        shape: 3,
    };
    let positions = spire.adjacent(placement.position);
    let mut neighbors = [UNLOADED_STATE; 2];
    if !placement.world.read(&positions, &mut neighbors) {
        return None;
    }
    spire.shape = shape_at_end(neighbors[0], neighbors[1], spire.down);
    encode(spire)
}

pub(crate) fn can_survive(world: World<'_>, pos: Pos, id: u32) -> bool {
    let Some(state) = decode(id) else {
        return true;
    };
    let [_, support_pos] = state.adjacent(pos);
    let mut support = [UNLOADED_STATE];
    world.read(&[support_pos], &mut support);
    has_support(world, support_pos, support[0], state.down)
}

pub(crate) fn has_support(world: World<'_>, pos: Pos, state: u32, down: bool) -> bool {
    // GalenaSpireBlock checks the top face when hanging and the bottom face when standing.
    decode(state).is_some_and(|other| other.down == down) || world.face_sturdy(pos, u8::from(down))
}

pub(crate) fn update_shape(update: &NeighborShape<'_>) -> Option<u32> {
    let mut spire = decode(update.state)?;
    if spire.waterlogged {
        crate::FLUIDS
            .get()?
            .schedule_default_tick(update.world, update.position, WATER);
    }
    let positions = spire.adjacent(update.position);
    let mut neighbors = [UNLOADED_STATE; 2];
    if !update.world.read(&positions, &mut neighbors) {
        return None;
    }
    for (pos, state) in positions.iter().zip(&mut neighbors) {
        if *pos == update.neighbor_position {
            *state = update.neighbor_state;
        }
    }
    let [tip, support] = neighbors;
    if !has_support(update.world, positions[1], support, spire.down) {
        return crate::CONTENT.get()?.state("minecraft:air");
    }
    spire.shape = shape_at_end(tip, support, spire.down);
    encode(spire)
}
