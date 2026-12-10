//! Released ElectricWireItem, ElectricalConnectorBlock and connector NBT.
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

use crate::street_light::StreetLight;
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{CollisionBox, UNLOADED_STATE},
    block_light,
    content::{
        self, Block, BlockMaterial, Content, ContentEvent, Placement, ShapeBox, State, World,
        WorldExtension,
    },
    effects::{self, Effects},
    entities::{self, Entities, EntitiesExtension},
    interaction::{
        self, BlockUseResult, Interaction, InteractionExtension, UseBlock, UseItem, UseOnBlock,
        UseResult,
    },
    items::{Item, Items},
    mobs::{self, Mobs, MobsExtension},
    placement_presentation::{self, PlacementPresentation},
    player_transactions::{self, SlotEdit, Transactions},
    private_mesh::{self, Mesh, PrivateMeshes, PrivateMeshesV3},
    stacks::{self, ItemStacks},
};

const ID: &str = "create_new_age:electrical_connector";
const LIGHT: &str = "create_new_age:street_light";
// Integer carrier fallback; exact collision and selection shapes are staged below.
const LIGHT_SHAPE: [ShapeBox; 5] = [
    ShapeBox {
        min: [4, 14, 4],
        max: [12, 16, 12],
    },
    ShapeBox {
        min: [2, 12, 2],
        max: [14, 14, 14],
    },
    ShapeBox {
        min: [3, 6, 3],
        max: [13, 12, 13],
    },
    ShapeBox {
        min: [4, 2, 4],
        max: [12, 6, 12],
    },
    ShapeBox {
        min: [5, 0, 5],
        max: [11, 2, 11],
    },
];
/// StreetLightBlock.getShape, exact release half-sixteenth boundaries.
fn light_shape() -> [CollisionBox; 5] {
    [
        ([4., 14., 4.], [12., 16., 12.]),
        ([2.5, 12., 2.5], [13.5, 14., 13.5]),
        ([3.5, 6., 3.5], [12.5, 12., 12.5]),
        ([4.5, 2., 4.5], [11.5, 6., 11.5]),
        ([5.5, 0., 5.5], [10.5, 2., 10.5]),
    ]
    .map(|(min, max)| CollisionBox {
        min: min.map(|v| v / 16.),
        max: max.map(|v| v / 16.),
    })
}
const DIRECTIONS: [&str; 6] = ["down", "up", "north", "south", "west", "east"];
const ROTATIONS: [(i16, i16); 6] = [(180, 0), (0, 0), (90, 0), (90, 180), (90, 270), (90, 90)];
const SHAPES: [[ShapeBox; 1]; 6] = [
    [ShapeBox {
        min: [4, 6, 4],
        max: [12, 16, 12],
    }],
    [ShapeBox {
        min: [4, 0, 4],
        max: [12, 10, 12],
    }],
    [ShapeBox {
        min: [4, 4, 6],
        max: [12, 12, 16],
    }],
    [ShapeBox {
        min: [4, 4, 0],
        max: [12, 12, 10],
    }],
    [ShapeBox {
        min: [6, 4, 4],
        max: [16, 12, 12],
    }],
    [ShapeBox {
        min: [0, 4, 4],
        max: [10, 12, 12],
    }],
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WireType {
    Copper,
    Iron,
    Gold,
    Diamond,
}

impl WireType {
    const ALL: [Self; 4] = [Self::Copper, Self::Iron, Self::Gold, Self::Diamond];

    pub const fn item(self) -> &'static str {
        match self {
            Self::Copper => "create_new_age:copper_wire",
            Self::Iron => "create_new_age:overcharged_iron_wire",
            Self::Gold => "create_new_age:overcharged_golden_wire",
            Self::Diamond => "create_new_age:overcharged_diamond_wire",
        }
    }

    const fn name(self) -> &'static str {
        match self {
            Self::Copper => "Copper Wire",
            Self::Iron => "Overcharged Iron Wire",
            Self::Gold => "Overcharged Golden Wire",
            Self::Diamond => "Overcharged Diamond Wire",
        }
    }

    const fn nbt_name(self) -> &'static str {
        match self {
            Self::Copper => "COPPER",
            Self::Iron => "OVERCHARGED_IRON",
            Self::Gold => "OVERCHARGED_GOLD",
            Self::Diamond => "OVERCHARGED_DIAMOND",
        }
    }

    pub fn conductivity(self, multiplier: f64) -> i64 {
        let base = match self {
            Self::Copper => 1024,
            Self::Iron => 2048,
            Self::Gold => 4096,
            Self::Diamond => 8192,
        };
        (f64::from(base) * multiplier) as i64
    }

    fn from_item(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|wire| wire.item() == id)
    }
}

type Tag = HashMap<String, Value>;
type Links = HashMap<Pos, WireType>;
static CONTENT: OnceLock<Content> = OnceLock::new();
static INTERACTION: OnceLock<Interaction> = OnceLock::new();
static STACKS: OnceLock<ItemStacks> = OnceLock::new();
static EFFECTS: OnceLock<Effects> = OnceLock::new();
static ENTITIES: OnceLock<Entities> = OnceLock::new();
static MOBS: OnceLock<Mobs> = OnceLock::new();
static PRIVATE_MESHES: OnceLock<PrivateMeshes> = OnceLock::new();
static WIRE_MESHES: OnceLock<PrivateMeshesV3> = OnceLock::new();
static PLACEMENT_PRESENTATION: OnceLock<PlacementPresentation> = OnceLock::new();
#[derive(Clone, Copy, PartialEq)]
struct PreviewInput {
    start: [f64; 3],
    end: [f64; 3],
    hit_block: Option<Pos>,
    max: i32,
    wire: WireType,
}
#[derive(Clone, Copy)]
struct PreviewLease {
    input: PreviewInput,
    count: usize,
    sent_at: u64,
}
type ViewerLeases = HashMap<i32, PreviewLease>;
static PREVIEWS: LazyLock<Mutex<HashMap<usize, ViewerLeases>>> = LazyLock::new(Mutex::default);
static PLAYER_TRANSACTIONS: OnceLock<Transactions> = OnceLock::new();
static LINK_MUTATION: Mutex<()> = Mutex::new(());
static NETWORKS: LazyLock<Mutex<HashMap<usize, crate::topology::Topology>>> =
    LazyLock::new(Mutex::default);
type Lights = HashMap<Pos, StreetLight>;
static LIGHTS: LazyLock<Mutex<HashMap<usize, Lights>>> = LazyLock::new(Mutex::default);
type Removal = (Pos, Links);
static REMOVED: LazyLock<Mutex<HashMap<usize, Vec<Removal>>>> = LazyLock::new(Mutex::default);

fn sync_network(world: World<'_>, position: Pos, links: Option<Links>) {
    let mut state = [content::UNLOADED_STATE];
    let pull = links.as_ref().is_some_and(|links| !links.is_empty())
        && world.read(&[position], &mut state)
        && selector(state[0]).is_some_and(|s| s.contains("mode=pull"));
    let mut networks = NETWORKS.lock().unwrap_or_else(PoisonError::into_inner);
    let network = networks.entry(world.id()).or_insert_with(|| {
        crate::topology::Topology::new(
            crate::config::get().depth,
            crate::config::get().conductivity,
        )
    });
    network.sync(position, links);
    network.set_pull(position, pull);
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    let content = content::require()?;
    content.require_state_shapes()?;
    content.require_extension(WorldExtension::DescribeState)?;
    content.require_extension(WorldExtension::ContentEntityTransaction)?;
    content.require_extension(WorldExtension::ContentEntityReplacement)?;
    content.require_extension(WorldExtension::Survival)?;
    content.require_extension(WorldExtension::Raycast)?;
    content.require_extension(WorldExtension::Outline)?;
    content.require_block_material()?;
    content.require_replaced()?;
    let interaction = interaction::require()?;
    interaction.require_extension(InteractionExtension::BlockUse)?;
    interaction.require_extension(InteractionExtension::PlaceHeldBlock)?;
    interaction.require_extension(InteractionExtension::ImmediateItemUse)?;
    let entities = entities::require()?;
    for extension in [
        EntitiesExtension::MayBuild,
        EntitiesExtension::Movement,
        EntitiesExtension::Players,
        EntitiesExtension::CombatEffects,
        EntitiesExtension::Player,
        EntitiesExtension::PlayerInventory,
        EntitiesExtension::PlayerFlight,
        EntitiesExtension::MobGeometry,
    ] {
        entities.require_extension(extension)?;
    }
    let _ = ENTITIES.set(entities);
    let _ = PLAYER_TRANSACTIONS.set(player_transactions::require()?);
    let _ = CONTENT.set(content);
    let _ = INTERACTION.set(interaction);
    let _ = STACKS.set(stacks::require()?);
    let effects = effects::require()?;
    let _ = EFFECTS.set(effects);
    let _ = PRIVATE_MESHES.set(private_mesh::require()?);
    let _ = WIRE_MESHES.set(private_mesh::require_v3()?);
    let _ = PLACEMENT_PRESENTATION.set(placement_presentation::require()?);
    let mobs = mobs::require()?;
    mobs.require_extension(MobsExtension::Taming)?;
    let _ = MOBS.set(mobs);
    crate::wire_visuals::require()?;
    Ok(())
}

pub fn register(
    items: Items,
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for wire in WireType::ALL {
        let model = format!(
            "create_new_age:item/{}",
            wire.item().split_once(':').unwrap().1
        );
        items.add_item(
            registry,
            &Item {
                id: wire.item(),
                display_name: wire.name(),
                carrier: "minecraft:string",
                model: &model,
            },
        )?;
    }
    let properties: Vec<_> = DIRECTIONS
        .into_iter()
        .flat_map(|face| ["inert", "pull"].map(move |mode| format!("facing={face},mode={mode}")))
        .collect();
    let states: Vec<_> = properties
        .iter()
        .enumerate()
        .map(|(i, properties)| {
            let face = i / 2;
            let (x, y) = ROTATIONS[face];
            State {
                properties,
                physical: "minecraft:stone",
                model: if i % 2 == 0 {
                    "create_new_age:block/electrical_connector/inert"
                } else {
                    "create_new_age:block/electrical_connector/pull"
                },
                rotating_model: "",
                x,
                y,
                orientation: [0., 0., 0., 1.],
                shape: &SHAPES[face],
            }
        })
        .collect();
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Electrical Connector",
            entity: ID,
            item_model: "create_new_age:item/electrical_connector",
            states: &states,
        },
        Some(placement),
    )?;
    content.set_block_material(
        registry,
        ID,
        &BlockMaterial {
            template: "minecraft:stone",
            hardness: Some(0.4),
            map_color: None,
        },
    )?;
    let light_properties: Vec<_> = (0..=15)
        .flat_map(|level| {
            ["inert", "pull"].map(move |mode| format!("light_level={level},mode={mode}"))
        })
        .collect();
    let light_states: Vec<_> = light_properties
        .iter()
        .enumerate()
        .map(|(i, properties)| {
            let level = i / 2;
            State {
                properties,
                // Keep the release's nonoccluding, nonreplaceable physics.
                physical: "minecraft:glass",
                model: match level {
                    0 => "create_new_age:street_light/unlit",
                    1..=5 => "create_new_age:street_light/lit_5",
                    6..=10 => "create_new_age:street_light/lit_10",
                    _ => "create_new_age:street_light/lit_15",
                },
                rotating_model: "",
                x: 0,
                y: 0,
                orientation: [0., 0., 0., 1.],
                shape: &LIGHT_SHAPE,
            }
        })
        .collect();
    content.add_block(
        registry,
        &Block {
            id: LIGHT,
            display_name: "Street Light",
            entity: LIGHT,
            item_model: "create_new_age:item/street_light",
            states: &light_states,
        },
        None,
    )?;
    let exact_light_shape = light_shape();
    let light = block_light::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (index, properties) in light_properties.iter().enumerate() {
        let selector = format!("{LIGHT}[{properties}]");
        content.set_state_shapes(
            registry,
            &selector,
            &exact_light_shape,
            &exact_light_shape,
            None,
        )?;
        light.set_emission(registry, &selector, (index / 2) as u8)?;
    }
    content.set_block_material(
        registry,
        LIGHT,
        &BlockMaterial {
            template: "minecraft:redstone_lamp",
            hardness: None,
            map_color: None,
        },
    )?;
    for (wire, physical) in WireType::ALL.into_iter().zip([
        "minecraft:copper_block",
        "minecraft:iron_block",
        "minecraft:gold_block",
        "minecraft:diamond_block",
    ]) {
        let id = format!("{}_block", wire.item());
        let name = format!("{} Block", wire.name());
        let path = id.split_once(':').unwrap().1;
        let model = format!("create_new_age:block/{path}");
        let item_model = format!("create_new_age:item/{path}");
        let states =
            [("axis=y", 0, 0), ("axis=x", 90, 90), ("axis=z", 90, 0)].map(|(properties, x, y)| {
                State {
                    properties,
                    physical,
                    model: &model,
                    rotating_model: "",
                    x,
                    y,
                    orientation: [0., 0., 0., 1.],
                    shape: &[],
                }
            });
        content.add_block(
            registry,
            &Block {
                id: &id,
                display_name: &name,
                entity: "",
                item_model: &item_model,
                states: &states,
            },
            Some(placement),
        )?;
    }
    crate::lamp_post::register(content, registry, placement)?;
    crate::machines::register(content, registry, placement)?;
    crate::motors::register(content, registry, placement)?;
    crate::thermal::register(content, registry, placement)?;
    crate::energising::register(content, registry, placement)?;
    let interaction = INTERACTION
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?;
    interaction.on_use_on_block(registry, use_wire)?;
    interaction.on_use_item(registry, use_air)?;
    interaction.on_use_block(registry, wrench)?;
    content.on_replaced(registry, replaced)?;
    content.on_tick(registry, tick)?;
    Ok(())
}

fn placement(context: Placement<'_>) -> Option<u32> {
    let content = *CONTENT.get()?;
    if crate::lamp_post::is_post(content, context.state) {
        return crate::lamp_post::place(content, context);
    }
    if crate::machines::is_machine(content, context.state) {
        return crate::machines::place(content, context);
    }
    if crate::motors::is_block(content, context.state) {
        return crate::motors::place(content, context);
    }
    if crate::energising::is_block(content, context.state) {
        return crate::energising::place(content, context);
    }
    if crate::thermal::is_block(content, context.state) {
        return crate::thermal::place(content, context);
    }
    if !is_connector(context.state) {
        return wire_block_placement(context);
    }
    // DirectionalBlock uses the opposite of the nearest looking direction.
    let yaw = context.yaw.to_radians();
    let pitch = context.pitch.to_radians();
    let (x, y, z) = (
        yaw.sin() * pitch.cos(),
        pitch.sin(),
        -yaw.cos() * pitch.cos(),
    );
    let facing = if x.abs() > z.abs() && x.abs() > y.abs() {
        if x > 0.0 { "east" } else { "west" }
    } else if z.abs() > y.abs() {
        if z > 0.0 { "south" } else { "north" }
    } else if y > 0.0 {
        "up"
    } else {
        "down"
    };
    CONTENT
        .get()?
        .state(&format!("{ID}[facing={facing},mode=inert]"))
}

fn wire_block_placement(context: Placement<'_>) -> Option<u32> {
    let content = CONTENT.get()?;
    let selector = content.describe_state(context.state)?;
    let id = selector.split_once('[')?.0;
    let axis = match context.face {
        0 | 1 => "y",
        2 | 3 => "z",
        4 | 5 => "x",
        _ => return None,
    };
    content.state(&format!("{id}[axis={axis}]"))
}

fn selector(state: u32) -> Option<String> {
    CONTENT
        .get()?
        .describe_state(state)
        .filter(|s| s.starts_with("create_new_age:electrical_connector["))
}

fn is_connector(state: u32) -> bool {
    selector(state).is_some() || light_selector(state).is_some()
}

fn light_selector(state: u32) -> Option<String> {
    CONTENT
        .get()?
        .describe_state(state)
        .filter(|s| s.starts_with("create_new_age:street_light["))
}

pub(crate) fn connector_kind(state: u32) -> Option<&'static str> {
    if selector(state).is_some() {
        Some(ID)
    } else if light_selector(state).is_some() {
        Some(LIGHT)
    } else {
        None
    }
}

pub(crate) fn receive_light_energy(world: World<'_>, pos: Pos, amount: i64, simulate: bool) -> i64 {
    let Some(snapshot) = world
        .entity_snapshot(pos)
        .filter(|s| light_selector(s.state).is_some())
    else {
        return 0;
    };
    let Ok(mut tag) = fastnbt::from_bytes::<Tag>(&snapshot.nbt) else {
        return 0;
    };
    let stored = match tag.get("energy") {
        Some(Value::Long(n)) => (*n).clamp(0, crate::config::get().light_capacity),
        _ => 0,
    };
    let accepted = amount.clamp(0, crate::config::get().light_capacity - stored);
    if accepted == 0 || simulate {
        return accepted;
    }
    tag.insert("energy".into(), Value::Long(stored + accepted));
    if fastnbt::to_bytes(&tag).is_ok_and(|bytes| world.compare_entity(pos, &snapshot, &bytes)) {
        accepted
    } else {
        0
    }
}

/// Actual receiver writes, never merely a simulated capacity.
pub fn accept_energy(world: World<'_>, pos: Pos, amount: i64) -> i64 {
    crate::stationary::service().map_or(0, |service| {
        service.transfer(world, pos, 0, amount, true, false)
    })
}

/// Transparent connector input. No graph lock spans another owner's callback;
/// reserve the selected path first, then refund exactly the unused bandwidth.
pub(crate) fn receive_connector(world: World<'_>, pos: Pos, amount: i64, simulate: bool) -> i64 {
    if amount <= 0 {
        return 0;
    }
    let Some(service) = crate::stationary::service() else {
        return 0;
    };
    let mut state = [content::UNLOADED_STATE];
    if !world.read(&[pos], &mut state) || selector(state[0]).is_none() {
        return 0;
    }
    let nodes = NETWORKS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&world.id())
        .map(|network| network.component_positions(pos))
        .unwrap_or_default();
    let consumers: Vec<_> = nodes
        .into_iter()
        .filter_map(|node| {
            let (target, face) = receiver(world, node)?;
            (service.access(world, target, face)
                & moddedmc_api::services::stationary_energy::RECEIVE
                != 0)
                .then_some((node, target, face))
        })
        .collect();
    if consumers.is_empty() {
        return 0;
    }
    let count = consumers.len() as i64;
    let share = amount / count + i64::from(amount % count != 0);
    let mut inserted = 0;
    while inserted < amount {
        let before = inserted;
        for &(node, target, face) in &consumers {
            if node == pos {
                continue;
            }
            let requested = share.min(amount - inserted);
            let accepted = if simulate {
                let path = NETWORKS
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .get(&world.id())
                    .and_then(|network| network.path_budget(pos, node));
                let Some(path) = path else {
                    continue;
                };
                let entries: Vec<_> = path
                    .edges
                    .iter()
                    .map(
                        |edge| moddedmc_api::services::stationary_energy::BudgetEntry {
                            id: edge.generation,
                            available: edge.available,
                        },
                    )
                    .collect();
                let offered = service.reserve_simulated(&entries, requested);
                if offered <= 0 {
                    continue;
                }
                let accepted = service.transfer(world, target, face, offered, true, true);
                service.refund_simulated(&entries, offered - accepted);
                accepted
            } else {
                let reservation = NETWORKS
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .get_mut(&world.id())
                    .and_then(|network| network.reserve(pos, node, requested));
                let Some(reservation) = reservation else {
                    continue;
                };
                let accepted =
                    service.transfer(world, target, face, reservation.offered, true, false);
                if let Some(network) = NETWORKS
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .get_mut(&world.id())
                {
                    network.settle(reservation, accepted);
                }
                accepted
            };
            inserted += accepted;
            if inserted == amount {
                break;
            }
        }
        if inserted == before {
            break;
        }
    }
    inserted
}

pub fn has_energy_storage(state: u32) -> bool {
    is_connector(state)
        || CONTENT.get().is_some_and(|&c| {
            crate::motors::is_motor(c, state) || crate::energising::is_block(c, state)
        })
}

fn receiver(world: World<'_>, node: Pos) -> Option<(Pos, u8)> {
    let mut state = [content::UNLOADED_STATE];
    if !world.read(&[node], &mut state) {
        return None;
    }
    if light_selector(state[0]).is_some() {
        return Some((node, 0));
    }
    let selector = selector(state[0])?;
    let face = DIRECTIONS
        .iter()
        .position(|face| selector.contains(&format!("facing={face}")))? as u8;
    let target = crate::machines::relative(node, face ^ 1);
    if !world.read(&[target], &mut state) {
        return None;
    }
    // Released ElectricalNetwork excludes other AbstractElectricalConnector
    // support blocks (including street lights), but accepts foreign stores.
    (!is_connector(state[0]) && state[0] != content::UNLOADED_STATE).then_some((target, face))
}

/// A pull connector can extract from its supporting brush.
pub fn pulls_from(world: World<'_>, pos: Pos, facing: &str) -> bool {
    let mut state = [content::UNLOADED_STATE];
    world.read(&[pos], &mut state)
        && selector(state[0])
            .is_some_and(|s| s.contains("mode=pull") && s.contains(&format!("facing={facing}")))
}

/// Released NetworkTicker also pulls from extraction-capable supporting
/// machines. Brushes have their own transient reservation path in machines::tick.
fn tick_pulls(world: World<'_>) {
    let Some(service) = crate::stationary::service() else {
        return;
    };
    let mut pulls = NETWORKS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&world.id())
        .map(|network| network.pulls().collect::<Vec<_>>())
        .unwrap_or_default();
    pulls.sort_unstable_by_key(|p| (p.x, p.y, p.z));
    for pos in pulls {
        let mut state = [content::UNLOADED_STATE];
        if !world.read(&[pos], &mut state) {
            continue;
        }
        let Some(s) = selector(state[0]).filter(|s| s.contains("mode=pull")) else {
            continue;
        };
        let Some(face) = DIRECTIONS
            .iter()
            .position(|face| s.contains(&format!("facing={face}")))
        else {
            continue;
        };
        let source = crate::machines::relative(pos, face as u8 ^ 1);
        service.move_to(world, source, face as u8, pos, 0, i64::MAX);
    }
}

struct LightStates {
    by_state: HashMap<u32, bool>,
    inert: [Option<u32>; 16],
    pull: [Option<u32>; 16],
}

static LIGHT_STATES: OnceLock<LightStates> = OnceLock::new();

fn light_states() -> Option<&'static LightStates> {
    let content = CONTENT.get()?;
    Some(LIGHT_STATES.get_or_init(|| {
        let mut by_state = HashMap::with_capacity(32);
        let mut inert = [None; 16];
        let mut pull = [None; 16];
        for level in 0..16usize {
            if let Some(id) = content.state(&format!("{LIGHT}[light_level={level},mode=inert]")) {
                by_state.insert(id, false);
                inert[level] = Some(id);
            }
            if let Some(id) = content.state(&format!("{LIGHT}[light_level={level},mode=pull]")) {
                by_state.insert(id, true);
                pull[level] = Some(id);
            }
        }
        LightStates {
            by_state,
            inert,
            pull,
        }
    }))
}

fn tick_lights(world: World<'_>, time: u64, events: &[ContentEvent]) {
    let Some(states) = light_states() else {
        return;
    };
    let mut worlds = LIGHTS.lock().unwrap_or_else(PoisonError::into_inner);
    let lights = worlds.entry(world.id()).or_default();
    for event in events {
        let is_light = states.by_state.contains_key(&event.state);
        if event.reason == content::UNLOADED || !is_light {
            if states.by_state.contains_key(&event.previous) {
                lights.remove(&event.position);
            }
        } else if matches!(
            event.reason,
            content::LOADED | content::STATE_CHANGED | content::MOVED_STATE_CHANGED
        ) {
            lights
                .entry(event.position)
                .or_insert_with(|| StreetLight::new(0, 15));
        }
    }
    if lights.is_empty() {
        return;
    }
    lights.retain(|&pos, light| {
        let Some(snapshot) = world.entity_snapshot(pos) else {
            return false;
        };
        let Some(&is_pull) = states.by_state.get(&snapshot.state) else {
            return false;
        };
        let Ok(mut tag) = fastnbt::from_bytes::<Tag>(&snapshot.nbt) else {
            return true;
        };
        let stored = match tag.get("energy") {
            Some(Value::Long(n)) => *n,
            _ => 0,
        };
        let requested = match tag.get("ScrollValue") {
            Some(Value::Int(n)) => (*n).clamp(0, 15) as u8,
            _ => 15,
        };
        let mut next = light.clone();
        next.storage.set_stored_energy(stored);
        next.requested = requested;
        let level = next.tick(time);
        let target = level
            .and_then(|level| {
                let table = if is_pull { &states.pull } else { &states.inert };
                table.get(usize::from(level)).copied().flatten()
            })
            .unwrap_or(snapshot.state);
        if stored == next.storage.stored && target == snapshot.state {
            *light = next;
            return true;
        }
        tag.insert("energy".into(), Value::Long(next.storage.stored));
        let Ok(bytes) = fastnbt::to_bytes(&tag) else {
            return true;
        };
        let committed = if target == snapshot.state {
            world.compare_entity(pos, &snapshot, &bytes)
        } else {
            world.compare_replace_entity(pos, &snapshot, target, Some(&bytes))
        };
        if committed {
            *light = next;
        }
        true
    });
}

fn pos_value(pos: Pos) -> Value {
    Value::List([pos.x, pos.y, pos.z].into_iter().map(Value::Int).collect())
}

fn parse_pos(value: &Value) -> Option<Pos> {
    let Value::List(values) = value else {
        return None;
    };
    let [Value::Int(x), Value::Int(y), Value::Int(z)] = values.as_slice() else {
        return None;
    };
    Some(Pos {
        x: *x,
        y: *y,
        z: *z,
    })
}

fn read_links(tag: &Tag) -> Option<Links> {
    let mut links = Links::new();
    let Some(value) = tag.get("connections") else {
        return Some(links);
    };
    let Value::List(entries) = value else {
        return None;
    };
    for entry in entries {
        let Value::Compound(entry) = entry else {
            return None;
        };
        let pos = parse_pos(entry.get("position")?)?;
        let Value::String(name) = entry.get("wire")? else {
            return None;
        };
        let wire = WireType::ALL
            .into_iter()
            .find(|wire| wire.nbt_name() == name)?;
        if links.insert(pos, wire).is_some() {
            return None;
        }
    }
    Some(links)
}

fn write_links(tag: &mut Tag, links: &Links) {
    let mut sorted: Vec<_> = links.iter().collect();
    sorted.sort_unstable_by_key(|(pos, _)| (pos.x, pos.y, pos.z));
    tag.insert(
        "connections".into(),
        Value::List(
            sorted
                .into_iter()
                .map(|(pos, wire)| {
                    Value::Compound(HashMap::from([
                        ("position".into(), pos_value(*pos)),
                        ("wire".into(), Value::String(wire.nbt_name().into())),
                    ]))
                })
                .collect(),
        ),
    );
}

fn read_binding(data: &[u8]) -> Option<Pos> {
    let ([x, y, z], []) = data.as_chunks::<4>() else {
        return None;
    };
    Some(Pos {
        x: i32::from_le_bytes(*x),
        y: i32::from_le_bytes(*y),
        z: i32::from_le_bytes(*z),
    })
}

fn binding(pos: Pos) -> [u8; 12] {
    let mut data = [0; 12];
    for (bytes, value) in data
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip([pos.x, pos.y, pos.z])
    {
        bytes.copy_from_slice(&value.to_le_bytes());
    }
    data
}

fn within_length(a: Pos, b: Pos, max: i32) -> bool {
    let squared: i128 = [(a.x, b.x), (a.y, b.y), (a.z, b.z)]
        .into_iter()
        .map(|(a, b)| (i128::from(a) - i128::from(b)).pow(2))
        .sum();
    squared <= i128::from(max).pow(2)
}

/// Decode and remove only our binding bytes, preserving all other stack data.
fn clear_saved_binding(saved: &[u8]) -> Option<(Pos, Vec<u8>)> {
    let mut stack: Tag = fastnbt::from_bytes(saved).ok()?;
    let Value::String(id) = stack.get("id")? else {
        return None;
    };
    WireType::from_item(id)?;
    let Value::Compound(components) = stack.get_mut("components")? else {
        return None;
    };
    let Value::Compound(custom) = components.get_mut("minecraft:custom_data")? else {
        return None;
    };
    let Value::ByteArray(raw) = custom.get("moddedmc:data")? else {
        return None;
    };
    let pos = read_binding(&raw.iter().map(|&b| b as u8).collect::<Vec<_>>())?;
    custom.remove("moddedmc:data");
    if custom.is_empty() {
        components.remove("minecraft:custom_data");
    }
    if components.is_empty() {
        stack.remove("components");
    }
    Some((pos, fastnbt::to_bytes(&stack).ok()?))
}

fn too_far(position: [f64; 3], bound: Pos, max: i32) -> bool {
    position
        .into_iter()
        .zip([bound.x, bound.y, bound.z])
        .map(|(p, b)| (p - f64::from(b)).powi(2))
        .sum::<f64>()
        > 3. * f64::from(max).powi(2)
}

fn preview_selection(saved: &[u8]) -> Option<(WireType, Pos)> {
    let stack: Tag = fastnbt::from_bytes(saved).ok()?;
    let Value::String(id) = stack.get("id")? else {
        return None;
    };
    let wire = WireType::from_item(id)?;
    let Value::Compound(components) = stack.get("components")? else {
        return None;
    };
    let Value::Compound(custom) = components.get("minecraft:custom_data")? else {
        return None;
    };
    let Value::ByteArray(raw) = custom.get("moddedmc:data")? else {
        return None;
    };
    Some((
        wire,
        read_binding(&raw.iter().map(|&b| b as u8).collect::<Vec<_>>())?,
    ))
}

/// Render only to the viewer, without mutating a link, inventory or world.
fn held_previews(world: World<'_>, time: u64) {
    use crate::wire_visuals::{endpoint, preview_mesh, preview_reach, view_direction};
    const KEYS: [&str; 5] = [
        "create_new_age:held_wire_0",
        "create_new_age:held_wire_1",
        "create_new_age:held_wire_2",
        "create_new_age:held_wire_3",
        "create_new_age:held_wire_4",
    ];
    let (Some(&entities), Some(&meshes), Some(&mobs)) =
        (ENTITIES.get(), WIRE_MESHES.get(), MOBS.get())
    else {
        return;
    };
    let mut previous = PREVIEWS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&world.id())
        .unwrap_or_default();
    let mut next = HashMap::new();
    for player in entities.players(world) {
        let Some(Some((wire, bound, eye, direction, range))) =
            entities.with_entity(world, player, |entity| {
                let selected = entity.player_selected_slot().filter(|&slot| slot < 9)?;
                let slot = if entity
                    .player_inventory_item(selected)
                    .is_some_and(|id| WireType::from_item(&id).is_some())
                {
                    selected
                } else if entity
                    .player_inventory_item(40)
                    .is_some_and(|id| WireType::from_item(&id).is_some())
                {
                    40
                } else {
                    return None;
                };
                let (wire, bound) = preview_selection(&entity.player_inventory_stack(slot)?)?;
                let view = entity.view()?;
                let mut eye = view.position;
                eye[1] += entity.eye_height()?;
                let mode = mobs.game_mode(entity)?;
                let range = preview_reach(
                    mode == 1,
                    entity.attribute_value("minecraft:block_interaction_range"),
                );
                Some((
                    wire,
                    bound,
                    eye,
                    view_direction(view.yaw, view.pitch),
                    range,
                ))
            })
        else {
            continue;
        };
        let Some(source) = world.entity_snapshot(bound) else {
            continue;
        };
        let Some(kind) = connector_kind(source.state) else {
            continue;
        };
        let start = endpoint(bound, kind);
        let mut end = std::array::from_fn(|i| eye[i] + direction[i] * range);
        let max = crate::config::get().wire_length;
        // Avoid tracing a remote endpoint that cannot produce any preview.
        let eye_distance = start
            .iter()
            .zip(eye)
            .map(|(a, b)| (a - b).powi(2))
            .sum::<f64>()
            .sqrt();
        if !eye_distance.is_finite() || eye_distance > 2.0 * f64::from(max) + range + 1.0 {
            continue;
        }
        let Some(hit) = world.outline(eye, end) else {
            continue;
        };
        // An entity closer than the outline wins the client hit result. The
        // release leaves its endpoint at full block reach in that case.
        let Some((_, entity)) = world.raycast(eye, hit.location.0, Some(player)) else {
            continue;
        };
        let hit_block = (entity.is_none() && hit.hit).then_some(hit.block);
        if entity.is_none() {
            let mut snapped = false;
            if hit.hit {
                if hit.block == bound {
                    continue;
                }
                if let Some(target) = world.entity_snapshot(hit.block)
                    && let Some(kind) = connector_kind(target.state)
                {
                    let Ok(tag) = fastnbt::from_bytes::<Tag>(&target.nbt) else {
                        continue;
                    };
                    let Some(links) = read_links(&tag) else {
                        continue;
                    };
                    if links.contains_key(&bound) {
                        continue;
                    }
                    end = endpoint(hit.block, kind);
                    snapped = true;
                }
            }
            if !snapped {
                let clipped: [f64; 3] =
                    std::array::from_fn(|i| hit.location.0[i] - direction[i] * 0.1);
                let distance_squared = |p: [f64; 3]| {
                    p.into_iter()
                        .zip(eye)
                        .map(|(a, b)| (a - b).powi(2))
                        .sum::<f64>()
                };
                if distance_squared(clipped) < distance_squared(end) {
                    end = clipped;
                }
            }
        }
        let input = PreviewInput {
            start,
            end,
            hit_block,
            max,
            wire,
        };
        // Refresh unchanged geometry less often; changed aim still updates on
        // the next preview tick. The longer TTL tolerates brief server stalls.
        if let Some(lease) = previous.get(&player).copied()
            && lease.input == input
            && time.saturating_sub(lease.sent_at) < 20
        {
            previous.remove(&player);
            next.insert(player, lease);
            continue;
        }
        let Some(mesh) = preview_mesh(start, end, max, wire) else {
            continue;
        };
        let count = mesh.quads.len().div_ceil(128);
        let previous_lease = previous.remove(&player);
        // Snap across hit targets and teleports. The client also checks mesh topology.
        let interpolate = previous_lease.is_some_and(|lease| {
            lease.count == count
                && lease.input.start == start
                && lease.input.wire == wire
                && lease.input.max == max
                && lease.input.hit_block == hit_block
                && lease
                    .input
                    .end
                    .iter()
                    .zip(end)
                    .map(|(a, b)| (a - b).powi(2))
                    .sum::<f64>()
                    <= 1.
        });
        let sent = KEYS
            .iter()
            .zip(mesh.quads.chunks(128).zip(mesh.light_samples.chunks(128)))
            .all(|(key, (chunk, samples))| {
                meshes.show(
                    world,
                    player,
                    key,
                    &Mesh {
                        texture: mesh.texture,
                        origin: start,
                        color: 0xffffffff,
                        ttl: 30,
                        first_person_only: true,
                        quads: chunk,
                    },
                    samples,
                    interpolate,
                )
            });
        let old = previous_lease.map_or(0, |lease| lease.count);
        if !sent {
            for key in KEYS.iter().take(old.max(count)) {
                meshes.clear(world, player, key);
            }
            continue;
        }
        for key in KEYS.iter().take(old).skip(count) {
            meshes.clear(world, player, key);
        }
        next.insert(
            player,
            PreviewLease {
                input,
                count,
                sent_at: time,
            },
        );
    }
    for (player, lease) in previous {
        for key in KEYS.iter().take(lease.count) {
            meshes.clear(world, player, key);
        }
    }
    if !next.is_empty() {
        PREVIEWS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(world.id(), next);
    }
}

fn tick_selected_wire(world: World<'_>) {
    let (Some(&entities), Some(&transactions)) = (ENTITIES.get(), PLAYER_TRANSACTIONS.get()) else {
        return;
    };
    let max = crate::config::get().wire_length;
    for id in entities.players(world) {
        entities.with_entity(world, id, |entity| {
            let Some(slot) = entity.player_selected_slot().filter(|&slot| slot < 9) else {
                return;
            };
            // Skip NBT serialization for the overwhelmingly common non-wire hand.
            if !entity
                .player_inventory_item(slot)
                .is_some_and(|id| WireType::from_item(&id).is_some())
            {
                return;
            }
            let Some(saved) = entity.player_inventory_stack(slot) else {
                return;
            };
            let Some((bound, replacement)) = clear_saved_binding(&saved) else {
                return;
            };
            let Some(view) = entity.view() else { return };
            let far = too_far(view.position, bound, max);
            let mut endpoint = [UNLOADED_STATE];
            // The player may tick before the endpoint chunk or its entity is ready.
            let removed = world.read(&[bound], &mut endpoint)
                && endpoint[0] != UNLOADED_STATE
                && !is_connector(endpoint[0]);
            if (removed || far)
                && entity.player_selected_slot() == Some(slot)
                && transactions.compare(
                    world,
                    entity,
                    &[SlotEdit {
                        slot,
                        expected: &saved,
                        replacement: &replacement,
                    }],
                    None,
                )
                && far
            {
                play(world, view.position, false);
                if let Some(player) = entity.as_player() {
                    player.action_bar(&format!("Wire is too far (maximum {max} blocks)"));
                }
            }
        });
    }
}

// Released ElectricWireItem plays its cues at the acting entity, not the connector.
fn play(world: World<'_>, position: [f64; 3], bound: bool) {
    if let Some(effects) = EFFECTS.get() {
        effects.play_sound(
            world,
            position,
            if bound {
                "minecraft:item.lead.tied"
            } else {
                "minecraft:item.lead.untied"
            },
            effects::SOUND_PLAYERS,
            1.,
            1.,
        );
    }
}

fn use_wire(context: &mut UseOnBlock<'_>) -> UseResult {
    let Some(wire) = WireType::from_item(context.item) else {
        return UseResult::Pass;
    };
    let world = context.world;
    let pos = context.position;
    let _lock = LINK_MUTATION.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(clicked) = world.entity_snapshot(pos).filter(|s| is_connector(s.state)) else {
        return UseResult::Pass;
    };
    let Some(first) = context.stack.data().as_deref().and_then(read_binding) else {
        if context.stack.set_data(&binding(pos)) {
            if let Some(view) = context.player.and_then(|entity| entity.view()) {
                play(world, view.position, true);
            }
            return UseResult::Success;
        }
        return UseResult::Fail;
    };
    if first == pos {
        context.stack.set_data(&[]);
        context.action_bar("Cannot connect a wire to itself");
        return UseResult::Fail;
    }
    if !within_length(first, pos, crate::config::get().wire_length) {
        context.action_bar(&format!(
            "Wire is too far (maximum {} blocks)",
            crate::config::get().wire_length
        ));
        return UseResult::Fail;
    }
    let Ok(mut clicked_tag) = fastnbt::from_bytes::<Tag>(&clicked.nbt) else {
        return UseResult::Fail;
    };
    let Some(mut clicked_links) = read_links(&clicked_tag) else {
        return UseResult::Fail;
    };
    if clicked_links.contains_key(&first) {
        context.stack.set_data(&[]);
        context.action_bar("Already connected");
        return UseResult::Fail;
    }
    let Some(source) = world
        .entity_snapshot(first)
        .filter(|s| is_connector(s.state))
    else {
        return UseResult::Fail;
    };
    let Ok(mut source_tag) = fastnbt::from_bytes::<Tag>(&source.nbt) else {
        return UseResult::Fail;
    };
    let Some(mut source_links) = read_links(&source_tag) else {
        return UseResult::Fail;
    };
    if source_links.contains_key(&pos) || context.stack.count() == 0 {
        return UseResult::Fail;
    }
    source_links.insert(pos, wire);
    clicked_links.insert(first, wire);
    write_links(&mut source_tag, &source_links);
    write_links(&mut clicked_tag, &clicked_links);
    let (Ok(source_bytes), Ok(clicked_bytes)) = (
        fastnbt::to_bytes(&source_tag),
        fastnbt::to_bytes(&clicked_tag),
    ) else {
        return UseResult::Fail;
    };
    if !context.stack.set_data(&[]) {
        return UseResult::Fail;
    }
    if !world.compare_entity(first, &source, &source_bytes) {
        context.stack.set_data(&binding(first));
        return UseResult::Fail;
    }
    if !world.compare_entity(pos, &clicked, &clicked_bytes) {
        // Restore only the incarnation we updated. Never overwrite a replacement block.
        if let Some(current) = world.entity_snapshot(first)
            && current.incarnation == source.incarnation
            && fastnbt::from_bytes::<Tag>(&current.nbt)
                .ok()
                .and_then(|tag| read_links(&tag))
                == Some(source_links)
        {
            world.compare_entity(first, &current, &source.nbt);
        }
        context.stack.set_data(&binding(first));
        return UseResult::Fail;
    }
    if !context.creative {
        context.stack.shrink(1);
    }
    sync_network(world, first, Some(source_links));
    sync_network(world, pos, Some(clicked_links));
    if let Some(view) = context.player.and_then(|entity| entity.view()) {
        play(world, view.position, true);
    }
    context.action_bar("Connected");
    UseResult::Consume
}

fn use_air(context: &mut UseItem<'_>) -> UseResult {
    if WireType::from_item(context.item).is_none()
        || !context.sneaking()
        || context
            .stack
            .data()
            .as_deref()
            .and_then(read_binding)
            .is_none()
    {
        return UseResult::Pass;
    }
    if context.stack.set_data(&[]) {
        if let Some(player) = context.player.and_then(|entity| entity.as_player()) {
            let pos = player.position();
            play(context.world, [pos.x, pos.y, pos.z], false);
            player.action_bar("Wire unbound");
        }
        UseResult::Success
    } else {
        UseResult::Fail
    }
}

fn wrench(context: &mut UseBlock<'_>) -> BlockUseResult {
    let Some(content) = CONTENT.get().copied() else {
        return BlockUseResult::Pass;
    };
    let post = crate::lamp_post::is_post(content, context.state);
    let motor = crate::motors::is_motor(content, context.state);
    let motor_block = crate::motors::is_block(content, context.state);
    let thermal = crate::thermal::is_wrenchable(content, context.state);
    let generator = crate::machines::is_machine(content, context.state);
    let energiser = crate::energising::is_block(content, context.state);
    let light = light_selector(context.state).is_some();
    let state = selector(context.state);
    if !post && !motor_block && !thermal && !generator && !energiser && !light && state.is_none() {
        return BlockUseResult::Pass;
    }
    let Some(stack) = context.stack.read() else {
        // Only extensions accept empty-hand value input in the release.
        if motor_block && !motor {
            if context.with_item && context.main_hand && !context.sneaking {
                return BlockUseResult::TryEmptyHand;
            }
            if crate::value_settings::open_empty(context) {
                return BlockUseResult::Success;
            }
        }
        return BlockUseResult::Pass;
    };
    let Some(info) = STACKS.get().and_then(|stacks| stacks.info(&stack)) else {
        return BlockUseResult::Pass;
    };
    let Ok(tag) = fastnbt::from_bytes::<Tag>(&stack) else {
        return BlockUseResult::Pass;
    };
    if generator
        && info.block
        && info.count > 0
        && let Some(Value::String(id)) = tag.get("id")
        && let Some(result) = crate::machines::magnet_place(content, context, id)
    {
        return result;
    }
    // The wrench is a Create item; it is not a New Age registration.
    if !matches!(tag.get("id"), Some(Value::String(id)) if id == "create:wrench") || info.count == 0
    {
        return BlockUseResult::Pass;
    }
    if context.sneaking || !context.player.is_some_and(|player| player.may_build()) {
        return BlockUseResult::Pass;
    }
    // Street lights inherit IWrenchable but have no axis or facing to rotate.
    if light {
        return BlockUseResult::Success;
    }
    if post {
        return if crate::lamp_post::wrench(
            content,
            context.world,
            context.position,
            context.state,
            context.face,
        ) {
            BlockUseResult::Success
        } else {
            BlockUseResult::Pass
        };
    }
    if motor {
        return if crate::motors::wrench(content, context.world, context.position) {
            BlockUseResult::Success
        } else {
            BlockUseResult::Fail
        };
    }
    // The released extension override fails normal wrench use: its entity is
    // not a MotorBlockEntity. Sneak pickup uses the shared tag.
    if motor_block {
        return BlockUseResult::Fail;
    }
    if thermal || generator || energiser {
        let result = if generator {
            crate::machines::wrench(content, context.world, context.position, context.face)
        } else if energiser {
            crate::energising::wrench(content, context.world, context.position, context.face)
        } else {
            crate::thermal::wrench(content, context.world, context.position, context.face)
        };
        return match result {
            Some(changed) => {
                if changed && let Some(effects) = EFFECTS.get() {
                    let pos = context.position;
                    effects.play_sound(
                        context.world,
                        [pos.x, pos.y, pos.z].map(|v| f64::from(v) + 0.5),
                        "minecraft:block.wooden_trapdoor.close",
                        effects::SOUND_BLOCKS,
                        0.25,
                        1.25,
                    );
                }
                BlockUseResult::Success
            }
            None => BlockUseResult::Pass,
        };
    }
    let Some(state) = state else {
        return BlockUseResult::Pass;
    };
    let next = if state.contains("mode=inert") {
        state.replace("mode=inert", "mode=pull")
    } else {
        state.replace("mode=pull", "mode=inert")
    };
    let Some(state) = content.state(&next) else {
        return BlockUseResult::Fail;
    };
    let Some(snapshot) = context
        .world
        .entity_snapshot(context.position)
        .filter(|s| s.state == context.state)
    else {
        return BlockUseResult::Fail;
    };
    if context
        .world
        .compare_replace_entity(context.position, &snapshot, state, Some(&snapshot.nbt))
    {
        if let Some(effects) = EFFECTS.get() {
            let pos = context.position;
            effects.play_sound(
                context.world,
                [pos.x, pos.y, pos.z].map(|v| f64::from(v) + 0.5),
                "minecraft:block.wooden_trapdoor.close",
                effects::SOUND_BLOCKS,
                0.25,
                1.25,
            );
        }
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    }
}

fn replaced(world: World<'_>, event: &ContentEvent) {
    if let Some(content) = CONTENT.get().copied() {
        crate::thermal::replaced(content, world, event);
    }
    if !is_connector(event.previous)
        || connector_kind(event.previous) == connector_kind(event.state)
        || event.reason == content::MOVED_STATE_CHANGED
    {
        return;
    }
    let Some(links) = world
        .entity(event.position)
        .and_then(|nbt| fastnbt::from_bytes::<Tag>(&nbt).ok())
        .and_then(|tag| read_links(&tag))
    else {
        return;
    };
    if !links.is_empty() {
        REMOVED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(world.id())
            .or_default()
            .push((event.position, links));
    }
}

fn tick(world: World<'_>, time: u64, events: &[ContentEvent]) {
    if let Some(content) = CONTENT.get().copied() {
        for event in events {
            crate::lamp_post::placed(content, world, event);
        }
        for event in events {
            crate::lamp_post::update(content, world, event);
        }
    }
    let removals = REMOVED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&world.id());
    let _lock = LINK_MUTATION.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(removals) = removals {
        let mut removed_edges = std::collections::HashSet::new();
        for (position, links) in removals {
            sync_network(world, position, None);
            for (other, wire) in links {
                let a = (position.x, position.y, position.z);
                let b = (other.x, other.y, other.z);
                if !removed_edges.insert(if a <= b { (a, b) } else { (b, a) }) {
                    continue;
                }
                if let Some(snapshot) = world
                    .entity_snapshot(other)
                    .filter(|s| is_connector(s.state))
                {
                    let Ok(mut tag) = fastnbt::from_bytes::<Tag>(&snapshot.nbt) else {
                        continue;
                    };
                    let Some(mut links) = read_links(&tag) else {
                        continue;
                    };
                    if links.remove(&position) != Some(wire) {
                        continue;
                    }
                    write_links(&mut tag, &links);
                    if !fastnbt::to_bytes(&tag)
                        .is_ok_and(|bytes| world.compare_entity(other, &snapshot, &bytes))
                    {
                        continue;
                    }
                    sync_network(world, other, Some(links));
                }
                let stack = HashMap::from([
                    ("id".to_owned(), Value::String(wire.item().into())),
                    ("count".to_owned(), Value::Int(1)),
                ]);
                if let (Some(stacks), Ok(bytes)) = (STACKS.get(), fastnbt::to_bytes(&stack)) {
                    stacks.spawn(
                        world,
                        [
                            f64::from(position.x) + 0.5,
                            f64::from(position.y) + 0.5,
                            f64::from(position.z) + 0.5,
                        ],
                        [0., 0.1, 0.],
                        &bytes,
                    );
                }
            }
        }
    }
    // A chunk unload removes its nodes from the active electrical graph.
    // Saved positions remain untouched, so a later load can restore the edge.
    for event in events {
        if (event.reason == content::UNLOADED
            && (is_connector(event.previous) || is_connector(event.state)))
            || (is_connector(event.previous) && !is_connector(event.state))
        {
            sync_network(world, event.position, None);
            continue;
        }
        if !matches!(event.reason, content::LOADED | content::STATE_CHANGED)
            || !is_connector(event.state)
        {
            continue;
        }
        let Some(snapshot) = world.entity_snapshot(event.position) else {
            continue;
        };
        let Ok(mut tag) = fastnbt::from_bytes::<Tag>(&snapshot.nbt) else {
            continue;
        };
        let Some(mut links) = read_links(&tag) else {
            continue;
        };
        let before = links.len();
        links.retain(|pos, _| {
            let mut state = [content::UNLOADED_STATE];
            !world.read(&[*pos], &mut state)
                || state[0] == content::UNLOADED_STATE
                || is_connector(state[0])
        });
        if links.len() != before {
            write_links(&mut tag, &links);
            let Ok(bytes) = fastnbt::to_bytes(&tag) else {
                continue;
            };
            if !world.compare_entity(event.position, &snapshot, &bytes) {
                continue;
            }
        }
        sync_network(world, event.position, Some(links));
    }
    if let Some(network) = NETWORKS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_mut(&world.id())
    {
        network.tick();
    }
    drop(_lock);
    // Rendering is read-only and deliberately outside the graph lock.
    if time.is_multiple_of(20) {
        let edges = NETWORKS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&world.id())
            .map(|network| network.visual_edges().collect::<Vec<_>>())
            .unwrap_or_default();
        crate::wire_visuals::tick(world, edges);
    }
    if let Some(content) = CONTENT.get().copied() {
        crate::thermal::tick(content, world, time, events);
        crate::motors::tick(content, world, events);
        crate::energising::tick(content, world, events);
        crate::machines::tick(content, world, time, events);
        tick_pulls(world);
    }
    tick_lights(world, time, events);
    tick_selected_wire(world);
    if time.is_multiple_of(5) {
        held_previews(world, time);
        if let (Some(&content), Some(&entities), Some(&meshes), Some(&presentations), Some(&mobs)) = (
            CONTENT.get(),
            ENTITIES.get(),
            PRIVATE_MESHES.get(),
            PLACEMENT_PRESENTATION.get(),
            MOBS.get(),
        ) {
            crate::magnet_preview::tick(content, world, entities, meshes, presentations, mobs);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn street_light_preserves_all_five_released_fractional_boxes() {
        let boxes = light_shape();
        assert_eq!(boxes[0].min, [4. / 16., 14. / 16., 4. / 16.]);
        assert_eq!(boxes[0].max, [12. / 16., 1., 12. / 16.]);
        for (box_, (edge, low, high)) in boxes[1..].iter().zip([
            (2.5, 12., 14.),
            (3.5, 6., 12.),
            (4.5, 2., 6.),
            (5.5, 0., 2.),
        ]) {
            assert_eq!(box_.min, [edge / 16., low / 16., edge / 16.]);
            assert_eq!(box_.max, [1. - edge / 16., high / 16., 1. - edge / 16.]);
        }
    }

    #[test]
    fn preview_requires_wire_identity_and_exact_binding() {
        let pos = Pos {
            x: -8,
            y: 64,
            z: 11,
        };
        let raw = fastnbt::ByteArray::new(binding(pos).into_iter().map(|b| b as i8).collect());
        let saved = |id: &str, raw: fastnbt::ByteArray| {
            fastnbt::to_bytes(&fastnbt::nbt!({"id":id,"count":3i32,"components":{"minecraft:custom_data":{"moddedmc:data":raw}}})).unwrap()
        };
        assert_eq!(
            preview_selection(&saved(
                "create_new_age:overcharged_diamond_wire",
                raw.clone()
            )),
            Some((WireType::Diamond, pos))
        );
        assert!(preview_selection(&saved("minecraft:string", raw)).is_none());
        assert!(
            preview_selection(&saved(
                "create_new_age:copper_wire",
                fastnbt::ByteArray::new(vec![0; 11])
            ))
            .is_none()
        );
        assert!(
            preview_selection(
                &fastnbt::to_bytes(
                    &fastnbt::nbt!({"id":"create_new_age:copper_wire","count":1i32})
                )
                .unwrap()
            )
            .is_none()
        );
    }

    #[test]
    fn selected_unbind_preserves_stack_components_and_checks_release_distance() {
        let pos = Pos { x: -1, y: 64, z: 9 };
        let original = fastnbt::nbt!({"id":"create_new_age:copper_wire", "count":3i32, "components":{"minecraft:custom_data":{"moddedmc:data":fastnbt::ByteArray::new(binding(pos).into_iter().map(|b| b as i8).collect()), "other":7i32}, "minecraft:custom_name":"test"}});
        let (found, bytes) = clear_saved_binding(&fastnbt::to_bytes(&original).unwrap()).unwrap();
        assert_eq!(found, pos);
        let expected = fastnbt::nbt!({"id":"create_new_age:copper_wire", "count":3i32, "components":{"minecraft:custom_data":{"other":7i32}, "minecraft:custom_name":"test"}});
        assert_eq!(fastnbt::from_bytes::<Value>(&bytes).unwrap(), expected);
        assert!(clear_saved_binding(&bytes).is_none());
        assert!(!too_far([15., 80., 25.], pos, 16));
        assert!(too_far([15., 80., 25.01], pos, 16));
    }

    #[test]
    fn release_wire_types_and_inclusive_euclidean_limit() {
        assert_eq!(
            WireType::ALL.map(|w| w.conductivity(1.0)),
            [1024, 2048, 4096, 8192]
        );
        assert_eq!(WireType::Copper.conductivity(0.33), 337);
        let origin = Pos::default();
        assert!(within_length(origin, Pos { x: 16, y: 0, z: 0 }, 16));
        assert!(!within_length(origin, Pos { x: 16, y: 1, z: 0 }, 16));
        assert!(within_length(origin, Pos { x: 9, y: 9, z: 9 }, 16));
        assert!(!within_length(
            origin,
            Pos {
                x: 10,
                y: 10,
                z: 10
            },
            16
        ));
    }

    #[test]
    fn connection_nbt_uses_source_keys_and_preserves_unrelated_fields() {
        let a = Pos {
            x: -32,
            y: 64,
            z: 19,
        };
        let b = Pos {
            x: -30,
            y: 65,
            z: 22,
        };
        let links = HashMap::from([(a, WireType::Gold), (b, WireType::Diamond)]);
        let mut tag = HashMap::from([("foreign".into(), Value::Long(71))]);
        write_links(&mut tag, &links);
        let roundtrip: Tag = fastnbt::from_bytes(&fastnbt::to_bytes(&tag).unwrap()).unwrap();
        assert_eq!(roundtrip["foreign"], Value::Long(71));
        assert_eq!(read_links(&roundtrip), Some(links));
        let Value::List(entries) = &roundtrip["connections"] else {
            panic!("not list")
        };
        let Value::Compound(entry) = &entries[0] else {
            panic!("not compound")
        };
        assert_eq!(entry["wire"], Value::String("OVERCHARGED_GOLD".into()));
        assert_eq!(entry["position"], pos_value(a));
        assert_eq!(read_binding(&binding(a)), Some(a));
        assert_eq!(read_binding(&[0; 11]), None);
    }
}
