mod field;

use std::{collections::HashMap, sync::OnceLock};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::{Pos, UNLOADED_STATE},
    block_light::BlockLight,
    block_physics::BlockPhysics,
    content::{
        self, Block, BlockMaterial, Content, ContentEvent, Placement, ShapeBox, State, World,
        WorldExtension,
    },
    interaction::{self, BlockUseResult, Interaction, InteractionExtension, UseBlock},
    stacks::{self, ItemStacks},
};

const ENTITY_ID: &str = "alexscaves:magnet";
const INITIAL_RANGE: i32 = 5;
const MINIMUM_RANGE: i32 = 1;
const MAXIMUM_RANGE: i32 = 64;
const MAXIMUM_INGOTS: i32 = 64;
const EXTENDER_INGOTS: &str = "ExtenderIngots";
const RETRACTOR_INGOTS: &str = "RetractorIngots";
const INGOTS: [&str; 2] = [
    "alexscaves:azure_neodymium_ingot",
    "alexscaves:scarlet_neodymium_ingot",
];
const MAGNETS: [(&str, &str, &str); 2] = [
    ("alexscaves:azure_magnet", "Azure Magnet", "azure_magnet"),
    (
        "alexscaves:scarlet_magnet",
        "Scarlet Magnet",
        "scarlet_magnet",
    ),
];

struct Face {
    name: &'static str,
    x: i16,
    y: i16,
    boxes: [ShapeBox; 3],
}

const fn bounds(min: [i16; 3], max: [i16; 3]) -> ShapeBox {
    ShapeBox { min, max }
}

const FACES: [Face; 6] = [
    Face {
        name: "down",
        x: 180,
        y: 0,
        boxes: [
            bounds([0, 0, 5], [6, 10, 11]),
            bounds([0, 10, 5], [16, 16, 11]),
            bounds([10, 0, 5], [16, 10, 11]),
        ],
    },
    Face {
        name: "up",
        x: 0,
        y: 0,
        boxes: [
            bounds([0, 6, 5], [6, 16, 11]),
            bounds([0, 0, 5], [16, 6, 11]),
            bounds([10, 6, 5], [16, 16, 11]),
        ],
    },
    Face {
        name: "north",
        x: 90,
        y: 0,
        boxes: [
            bounds([0, 5, 0], [6, 11, 10]),
            bounds([0, 5, 10], [16, 11, 16]),
            bounds([10, 5, 0], [16, 11, 10]),
        ],
    },
    Face {
        name: "south",
        x: 270,
        y: 0,
        boxes: [
            bounds([10, 5, 6], [16, 11, 16]),
            bounds([0, 5, 0], [16, 11, 6]),
            bounds([0, 5, 6], [6, 11, 16]),
        ],
    },
    Face {
        name: "west",
        x: 90,
        y: 270,
        boxes: [
            bounds([0, 5, 10], [10, 11, 16]),
            bounds([10, 5, 0], [16, 11, 16]),
            bounds([0, 5, 0], [10, 11, 6]),
        ],
    },
    Face {
        name: "east",
        x: 90,
        y: 90,
        boxes: [
            bounds([6, 5, 0], [16, 11, 6]),
            bounds([0, 5, 0], [6, 11, 16]),
            bounds([6, 5, 10], [16, 11, 16]),
        ],
    },
];

type Compound = HashMap<String, Value>;
static STATE_IDS: OnceLock<[[[u32; 2]; 6]; 2]> = OnceLock::new();
static INTERACTION: OnceLock<Interaction> = OnceLock::new();
static STACKS: OnceLock<ItemStacks> = OnceLock::new();

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Upgrades {
    extenders: i32,
    retractors: i32,
}

impl Upgrades {
    fn read(nbt: &Compound) -> Option<Self> {
        fn count(nbt: &Compound, name: &str) -> Option<i32> {
            match nbt.get(name) {
                None => Some(0),
                Some(Value::Int(count)) if (0..=MAXIMUM_INGOTS).contains(count) => Some(*count),
                _ => None,
            }
        }
        let extenders = count(nbt, EXTENDER_INGOTS)?;
        let retractors = count(nbt, RETRACTOR_INGOTS)?;
        (extenders + retractors <= MAXIMUM_INGOTS).then_some(Self {
            extenders,
            retractors,
        })
    }

    fn write(self, nbt: &mut Compound) {
        nbt.insert(EXTENDER_INGOTS.into(), Value::Int(self.extenders));
        nbt.insert(RETRACTOR_INGOTS.into(), Value::Int(self.retractors));
    }

    fn range(self) -> i32 {
        (INITIAL_RANGE + self.extenders - self.retractors).clamp(MINIMUM_RANGE, MAXIMUM_RANGE)
    }

    fn add(self, extend: bool) -> Option<Self> {
        if self.extenders + self.retractors >= MAXIMUM_INGOTS {
            return None;
        }
        if extend && self.range() < MAXIMUM_RANGE {
            Some(Self {
                extenders: self.extenders + 1,
                ..self
            })
        } else if !extend && self.range() > MINIMUM_RANGE {
            Some(Self {
                retractors: self.retractors + 1,
                ..self
            })
        } else {
            None
        }
    }
}

fn properties(face: &Face, powered: bool) -> String {
    format!("facing={},powered={powered}", face.name)
}

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    for extension in [
        WorldExtension::Dimension,
        WorldExtension::NeighborSignal,
        WorldExtension::CompareState,
        WorldExtension::ContentEntityTransaction,
        WorldExtension::BlockEntities,
        WorldExtension::Signal,
        WorldExtension::ComparatorOutputUpdate,
    ] {
        content.require_extension(extension)?;
    }
    content.require_replaced()?;
    let interaction = interaction::require()?;
    interaction.require_extension(InteractionExtension::BlockUse)?;
    interaction.require_extension(InteractionExtension::HandBlockTransaction)?;
    let _ = INTERACTION.set(interaction);
    let _ = STACKS.set(stacks::require()?);
    field::require()
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    light: BlockLight,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for (id, name, model) in MAGNETS {
        let item_model = format!("alexscaves:item/{model}");
        let block_model = format!("alexscaves:block/{model}");
        let descriptors: Vec<_> = [1, 0, 2, 3, 4, 5]
            .into_iter()
            .flat_map(|direction| {
                let face = &FACES[direction];
                [
                    (face, properties(face, false)),
                    (face, properties(face, true)),
                ]
            })
            .collect();
        let states: Vec<_> = descriptors
            .iter()
            .map(|(face, properties)| State {
                properties,
                physical: "minecraft:iron_chain[axis=y,waterlogged=false]",
                model: &block_model,
                rotating_model: "",
                x: face.x,
                y: face.y,
                orientation: [0., 0., 0., 1.],
                shape: &face.boxes,
            })
            .collect();
        content.add_block(
            registry,
            &Block {
                id,
                display_name: name,
                entity: ENTITY_ID,
                item_model: &item_model,
                states: &states,
            },
            Some(crate::place),
        )?;
        content.set_block_material(
            registry,
            id,
            &BlockMaterial {
                template: "minecraft:cake",
                hardness: None,
                map_color: Some("metal"),
            },
        )?;
        physics.set(registry, id, 4.0, 12.0, true, "minecraft:iron_block")?;
        for (_, properties) in &descriptors {
            light.set_emission(registry, &format!("{id}[{properties}]"), 3)?;
        }
    }

    content.on_replaced(registry, replaced)?;
    INTERACTION
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .on_use_block(registry, use_block)
}

fn ids() -> Option<&'static [[[u32; 2]; 6]; 2]> {
    let content = *crate::CONTENT.get()?;
    Some(STATE_IDS.get_or_init(|| {
        std::array::from_fn(|color| {
            let (id, _, _) = MAGNETS[color];
            std::array::from_fn(|direction| {
                [false, true].map(|power| {
                    content
                        .state(&format!("{id}[{}]", properties(&FACES[direction], power)))
                        .unwrap_or(UNLOADED_STATE)
                })
            })
        })
    }))
}

fn decode(state: u32) -> Option<(usize, usize)> {
    if state == UNLOADED_STATE {
        return None;
    }
    ids()?.iter().enumerate().find_map(|(color, directions)| {
        directions
            .iter()
            .position(|states| states.contains(&state))
            .map(|direction| (color, direction))
    })
}

pub(crate) fn handles_state(state: u32) -> bool {
    decode(state).is_some()
}

pub(crate) fn place(placement: Placement<'_>) -> Option<u32> {
    let (color, _) = decode(placement.state)?;
    let face = usize::from(placement.face ^ 1);
    let powered = placement.world.has_neighbor_signal(placement.position);
    ids()?[color]
        .get(face)
        .map(|states| states[usize::from(powered)])
}

pub(crate) fn tick(world: World<'_>, _tick: u64, events: &[ContentEvent]) {
    for event in events {
        if !matches!(
            event.reason,
            content::NEIGHBOR_CHANGED | content::STATE_CHANGED | content::LOADED
        ) {
            continue;
        }
        let mut current = [UNLOADED_STATE];
        if !world.read(&[event.position], &mut current) {
            continue;
        }
        let Some((color, direction)) = decode(current[0]) else {
            continue;
        };
        let Some(ids) = ids() else {
            return;
        };
        let powered = world.has_neighbor_signal(event.position);
        let next = ids[color][direction][usize::from(powered)];
        if next != UNLOADED_STATE
            && next != current[0]
            && world.compare_state(event.position, current[0], next)
        {
            world.update_neighbors(Pos {
                y: event.position.y - 1,
                ..event.position
            });
        }
    }
    field::tick(world, events);
}

fn use_block(args: &mut UseBlock<'_>) -> BlockUseResult {
    if let Some(result) = crate::dinosaur_chops::use_block(args) {
        result
    } else if apply_ingot(args).is_some() {
        BlockUseResult::Success
    } else {
        BlockUseResult::TryEmptyHand
    }
}

fn apply_ingot(args: &mut UseBlock<'_>) -> Option<()> {
    if args.sneaking || !args.with_item || args.stack.count() == 0 {
        return None;
    }
    let (color, _) = decode(args.state)?;
    let original_hand = args.stack.read()?;
    let mut held: Compound = fastnbt::from_bytes(&original_hand).ok()?;
    let Value::String(id) = held.get("id")? else {
        return None;
    };
    let ingot = INGOTS.iter().position(|&item| item == id)?;
    let snapshot = args.world.entity_snapshot(args.position)?;
    if snapshot.state != args.state {
        return None;
    }
    let mut nbt = fastnbt::from_bytes::<Compound>(&snapshot.nbt).ok()?;
    Upgrades::read(&nbt)?.add(color == ingot)?.write(&mut nbt);
    let replacement = fastnbt::to_bytes(&nbt).ok()?;
    if args.creative {
        return args
            .world
            .compare_entity(args.position, &snapshot, &replacement)
            .then_some(());
    }
    let remaining = i32::try_from(args.stack.count()).ok()? - 1;
    let replacement_hand = if remaining == 0 {
        Vec::new()
    } else {
        held.insert("count".into(), Value::Int(remaining));
        fastnbt::to_bytes(&held).ok()?
    };
    args.compare_hand_block(&original_hand, &replacement_hand, &snapshot, &replacement)
        .then_some(())
}

fn replaced(world: World<'_>, event: &ContentEvent) {
    let Some((color, _)) = decode(event.previous) else {
        return;
    };
    if event.reason == content::MOVED_STATE_CHANGED
        || decode(event.state).is_some_and(|(next, _)| next == color)
    {
        return;
    }
    world.update_comparator_output(event.position);
    let Some(data) = world.block_entity(event.position) else {
        return;
    };
    let Ok(nbt) = fastnbt::from_bytes::<Compound>(&data) else {
        return;
    };
    let (Some(upgrades), Some(stacks)) = (Upgrades::read(&nbt), STACKS.get()) else {
        return;
    };
    let pos = event.position;
    let center = [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y) + 0.5,
        f64::from(pos.z) + 0.5,
    ];
    for (ingot, count) in [
        (INGOTS[color], upgrades.extenders),
        (INGOTS[color ^ 1], upgrades.retractors),
    ] {
        if count > 0
            && let Ok(stack) = fastnbt::to_bytes(&Compound::from([
                ("id".into(), Value::String(ingot.into())),
                ("count".into(), Value::Int(count)),
            ]))
            && stacks.spawn(world, center, [0.0; 3], &stack).is_none()
        {
            moddedmc_api::warn("Failed to drop a magnet's stored neodymium ingots");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retracing_the_range_cannot_bypass_the_ingot_cap() {
        let crowded = Upgrades {
            extenders: 32,
            retractors: 32,
        };
        assert_eq!(crowded.range(), INITIAL_RANGE);
        assert_eq!(crowded.add(true), None);
        assert_eq!(crowded.add(false), None);
        assert_eq!(
            Upgrades {
                extenders: 0,
                retractors: 4
            }
            .add(false),
            None
        );
        assert_eq!(
            Upgrades {
                extenders: 59,
                retractors: 0
            }
            .add(true),
            None
        );
    }
}
