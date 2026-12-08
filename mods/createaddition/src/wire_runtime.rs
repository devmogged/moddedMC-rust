//! Native stationary connector/relay gameplay. The graph remains a cache of
//! authoritative block-entity endpoints; unloaded chunks are never forced in.
use crate::wire_graph::{
    BlockPos, ConnectError, NodeKind, NodeRotation, Port, Vertex, WireGraph, WireType,
};
use fastnbt::{ByteArray, Value};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::CollisionBox,
    content::{
        self, Block, BlockUpdate, Content, ContentEvent, EntitySnapshot, Placement, ShapeBox,
        State, World,
    },
    effects::{self, Effects, SOUND_BLOCKS},
    entities::{self, Entities, EntitiesExtension, Entity},
    interaction::{
        self, BlockUseResult, Interaction, InteractionExtension, PlayerWillDestroy, UseBlock,
        UseOnBlock, UseResult,
    },
    items::{self, Item},
    player_transactions::{self, SlotEdit, Transactions},
    private_mesh::{self, Mesh, PrivateMeshes},
    saved_data::{self, Key, SavedData},
    services::{
        create_contraption,
        create_wrench::{self, Wrench},
    },
    stacks::{self, ItemStacks},
};
use std::{
    collections::{BTreeMap, HashMap, hash_map::RandomState},
    hash::BuildHasher,
    sync::{Mutex, OnceLock, PoisonError},
};

type Compound = HashMap<String, Value>;
const IDS: [&str; 4] = [
    "createaddition:connector",
    "createaddition:small_light_connector",
    "createaddition:large_connector",
    "createaddition:redstone_relay",
];
pub(crate) const CONNECTOR_IDS: [&str; 3] = [IDS[0], IDS[1], IDS[2]];
const NAMES: [&str; 4] = [
    "Connector",
    "Small Light Connector",
    "Large Connector",
    "Redstone Relay",
];
const FACES: [&str; 6] = ["down", "up", "north", "south", "west", "east"];
const MODES: [&str; 4] = ["none", "pull", "push", "passive"];
const SPOOL: &str = "createaddition:spool";
const DIR: [[i32; 3]; 6] = [
    [0, -1, 0],
    [0, 1, 0],
    [0, 0, -1],
    [0, 0, 1],
    [-1, 0, 0],
    [1, 0, 0],
];
static CONTENT: OnceLock<Content> = OnceLock::new();
static INTERACTION: OnceLock<Interaction> = OnceLock::new();
static STACKS: OnceLock<ItemStacks> = OnceLock::new();
static EFFECTS: OnceLock<Effects> = OnceLock::new();
static PRIVATE_MESHES: OnceLock<PrivateMeshes> = OnceLock::new();
static ENTITIES: OnceLock<Entities> = OnceLock::new();
static TRANSACTIONS: OnceLock<Transactions> = OnceLock::new();
static WRENCH: OnceLock<Wrench> = OnceLock::new();
static DATA: OnceLock<SavedData> = OnceLock::new();
static KEY: OnceLock<Key> = OnceLock::new();
static STATES: OnceLock<HashMap<u32, Spec>> = OnceLock::new();
static WORLDS: Mutex<Option<HashMap<usize, Runtime>>> = Mutex::new(None);

// The dispatcher must access our own endpoint during a synchronous active
// move even when the operator disables externally initiated passive I/O.
thread_local! {
    static ACTIVE_ENDPOINT: std::cell::Cell<Option<(usize, Pos, u8)>> = const { std::cell::Cell::new(None) };
}

fn with_active_endpoint<T>(world: World<'_>, p: Pos, face: u8, f: impl FnOnce() -> T) -> T {
    struct Restore(Option<(usize, Pos, u8)>);
    impl Drop for Restore {
        fn drop(&mut self) {
            ACTIVE_ENDPOINT.with(|slot| slot.set(self.0));
        }
    }
    let _restore = Restore(ACTIVE_ENDPOINT.with(|slot| slot.replace(Some((world.id(), p, face)))));
    f()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Spec {
    block: u8,
    face: u8,
    mode: u8,
    girder: bool,
    powered: bool,
    vertical: bool,
}
impl Spec {
    fn kind(self) -> NodeKind {
        match self.block {
            2 => NodeKind::Large,
            3 => NodeKind::Relay,
            _ => NodeKind::Small,
        }
    }
    fn id(self) -> &'static str {
        IDS[self.block as usize]
    }
    fn props(self) -> String {
        if self.block == 3 {
            format!(
                "facing={},vertical={},powered={},rotation=none",
                FACES[self.face as usize], self.vertical, self.powered
            )
        } else {
            let mut props = format!(
                "facing={},mode={},variant={},rotation=none",
                FACES[self.face as usize],
                MODES[self.mode as usize],
                if self.girder { "girder" } else { "default" }
            );
            if self.block == 1 {
                props.push_str(if self.powered {
                    ",powered=true"
                } else {
                    ",powered=false"
                });
            }
            props
        }
    }
    fn state(self) -> Option<u32> {
        CONTENT
            .get()?
            .state(&format!("{}[{}]", self.id(), self.props()))
    }
    fn transformed(mut self, axis: u8, turns: u8, rotation: NodeRotation) -> Self {
        // RedstoneRelayBlock.transform only rotates HORIZONTAL_FACING about Y.
        // The released connector NodeRotation.rotate also flips the facing on
        // a half turn about X/Z, even when it is parallel to that axis.
        if self.block == 3 && axis != 1 {
            return self;
        }
        if self.block != 3 && axis != 1 && turns == 2 {
            self.face ^= 1;
            return self;
        }
        let [x, y, z] = DIR[self.face as usize];
        let BlockPos(x, y, z) = rotation.apply(BlockPos(x, y, z));
        if let Some(face) = DIR.iter().position(|&v| v == [x, y, z]) {
            self.face = face as u8;
        }
        self
    }
    fn limit(self, receive: bool) -> i32 {
        self.limit_with(receive, crate::config::get())
    }
    fn limit_with(self, receive: bool, settings: &crate::config::Settings) -> i32 {
        let (input, output) = if self.block == 2 {
            (
                settings.large_connector_max_input,
                settings.large_connector_max_output,
            )
        } else {
            (
                settings.small_connector_max_input,
                settings.small_connector_max_output,
            )
        };
        if receive { input } else { output }
    }
    fn model(self) -> String {
        if self.block == 3 {
            return format!(
                "createaddition:block/redstone_relay/redstone_relay_{}",
                if self.powered { "on" } else { "off" }
            );
        }
        let folder = ["small", "small_light", "large"][self.block as usize];
        let mode = MODES[self.mode as usize];
        let suffix = if self.block == 1 && !self.powered {
            "_off"
        } else {
            ""
        };
        format!("createaddition:block/connector/{folder}/{mode}{suffix}")
    }
    fn model_rotation(self) -> (i16, i16) {
        let y = [0, 0, 180, 0, 90, 270][self.face as usize];
        if self.block == 3 {
            (
                if self.vertical { 90 } else { 0 },
                (y + if self.vertical { 0 } else { 90 }) % 360,
            )
        } else {
            match self.face {
                0 => (0, 180),
                1 => (180, 180),
                _ => (90, y),
            }
        }
    }
    fn shape(self) -> Vec<ShapeBox> {
        let boxes = if self.block == 3 {
            vec![
                ([0, 0, 0], [16, 2, 16]),
                ([1, 0, 6], [5, 7, 10]),
                ([11, 0, 6], [15, 7, 10]),
            ]
        } else if self.block == 2 {
            vec![([5, 0, 5], [11, 7, 11])]
        } else if self.block == 1 {
            vec![([6, 0, 6], [10, 5, 10]), ([5, 4, 5], [11, 10, 11])]
        } else {
            vec![([6, 0, 6], [10, 5, 10])]
        };
        boxes
            .into_iter()
            .map(|(mut min, mut max)| {
                if self.block == 3 && !self.vertical {
                    if self.face < 4 {
                        min.swap(0, 2);
                        max.swap(0, 2);
                    }
                } else {
                    // Base is on the downward support. Rotate into the actual support face.
                    let transform = |[x, y, z]: [i16; 3]| match self.face {
                        0 => [x, y, z],
                        1 => [x, 16 - y, 16 - z],
                        2 => [x, z, y],
                        3 => [x, 16 - z, 16 - y],
                        4 => [y, z, x],
                        _ => [16 - y, z, 16 - x],
                    };
                    let mut lo = [16; 3];
                    let mut hi = [0; 3];
                    for a in [min[0], max[0]] {
                        for b in [min[1], max[1]] {
                            for c in [min[2], max[2]] {
                                let p = transform([a, b, c]);
                                for i in 0..3 {
                                    lo[i] = lo[i].min(p[i]);
                                    hi[i] = hi[i].max(p[i]);
                                }
                            }
                        }
                    }
                    min = lo;
                    max = hi;
                }
                ShapeBox { min, max }
            })
            .collect()
    }
    fn available(self, vertex: &Vertex, hit: [f32; 3]) -> Option<u8> {
        self.available_precise(vertex, hit.map(f64::from))
    }

    fn available_precise(self, vertex: &Vertex, hit: [f64; 3]) -> Option<u8> {
        let [x, _, z] = hit;
        let (first, last) = if self.block == 3 {
            let output = if self.vertical {
                match self.face {
                    2 => x < 0.5,
                    3 => x > 0.5,
                    4 => z > 0.5,
                    _ => z < 0.5,
                }
            } else {
                match self.face {
                    2 => z < 0.5,
                    3 => z > 0.5,
                    4 => x < 0.5,
                    _ => x > 0.5,
                }
            };
            if output { (4, 8) } else { (0, 4) }
        } else {
            (0, self.kind().count())
        };
        (first..last).find(|slot| !vertex.slots.contains_key(slot))
    }
}
fn specs(block: u8) -> Vec<Spec> {
    let mut out = Vec::new();
    for face in [2, 3, 4, 5, 0, 1] {
        if block == 3 {
            if face < 2 {
                continue;
            }
            for vertical in [false, true] {
                for powered in [false, true] {
                    out.push(Spec {
                        block,
                        face,
                        mode: 0,
                        girder: false,
                        powered,
                        vertical,
                    });
                }
            }
        } else {
            for mode in 0..4 {
                for girder in [false, true] {
                    for powered in [false, true] {
                        if powered && block != 1 {
                            continue;
                        }
                        out.push(Spec {
                            block,
                            face,
                            mode,
                            girder,
                            powered,
                            vertical: false,
                        });
                    }
                }
            }
        }
    }
    out
}
fn states() -> &'static HashMap<u32, Spec> {
    STATES.get_or_init(|| {
        (0..4)
            .flat_map(specs)
            .filter_map(|s| Some((s.state()?, s)))
            .collect()
    })
}
fn bp(p: Pos) -> BlockPos {
    BlockPos(p.x, p.y, p.z)
}
fn pos(BlockPos(x, y, z): BlockPos) -> Pos {
    Pos { x, y, z }
}
fn offset(p: Pos, face: u8) -> Pos {
    let [x, y, z] = DIR[face as usize];
    Pos {
        x: p.x + x,
        y: p.y + y,
        z: p.z + z,
    }
}
fn actual(world: World<'_>, p: Pos) -> Option<u32> {
    let mut s = [content::UNLOADED_STATE];
    world
        .read(&[p], &mut s)
        .then_some(s[0])
        .filter(|v| *v != content::UNLOADED_STATE)
}
pub fn require(api: Content) -> Result<(), InterfaceUnavailable> {
    api.require_extension(content::WorldExtension::Dimension)?;
    api.require_extension(content::WorldExtension::GameTime)?;
    api.require_extension(content::WorldExtension::Signal)?;
    api.require_extension(content::WorldExtension::SupportFaces)?;
    api.require_extension(content::WorldExtension::Destroy)?;
    api.require_extension(content::WorldExtension::DescribeState)?;
    let interaction = interaction::require()?;
    interaction.require_extension(InteractionExtension::BlockUse)?;
    interaction.require_extension(InteractionExtension::PlayerWillDestroy)?;
    let _ = CONTENT.set(api);
    let _ = INTERACTION.set(interaction);
    let _ = STACKS.set(stacks::require()?);
    let effects = effects::require()?;
    let _ = EFFECTS.set(effects);
    let _ = PRIVATE_MESHES.set(private_mesh::require()?);
    let entities = entities::require()?;
    for extension in [
        EntitiesExtension::PlayerInventory,
        EntitiesExtension::PlayerFlight,
        EntitiesExtension::Players,
        EntitiesExtension::Movement,
    ] {
        entities.require_extension(extension)?;
    }
    let _ = ENTITIES.set(entities);
    let _ = TRANSACTIONS.set(player_transactions::require()?);
    let _ = WRENCH.set(create_wrench::require()?);
    create_contraption::require()?;
    let _ = DATA.set(saved_data::require()?);
    crate::wire_visuals::require()?;
    Ok(())
}
pub fn register(reg: &mut Registry<'_>, place: content::Place) -> Result<(), RegistrationError> {
    let api = CONTENT.get().ok_or(RegistrationError::InvalidDefinition)?;
    let items = items::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (id, name) in [
        (SPOOL, "Spool"),
        (WireType::Copper.spool(), "Copper Spool"),
        (WireType::Gold.spool(), "Gold Spool"),
        (WireType::Electrum.spool(), "Electrum Spool"),
        (WireType::Festive.spool(), "Festive Spool"),
    ] {
        let model = format!("createaddition:item/{}", id.split_once(':').unwrap().1);
        items.add_item(
            reg,
            &Item {
                id,
                display_name: name,
                carrier: "minecraft:paper",
                model: &model,
            },
        )?;
    }
    // Rotation is transient contraption data, not a 10x Cartesian state
    // multiplier. Apply the released transform at the settlement boundary.
    for block in 0..4 {
        let specs = specs(block);
        let props: Vec<_> = specs.iter().map(|s| s.props()).collect();
        let models: Vec<_> = specs.iter().map(|s| s.model()).collect();
        let shapes: Vec<_> = specs.iter().map(|s| s.shape()).collect();
        let item_model = match block {
            0 => "createaddition:block/connector/small/item",
            1 => "createaddition:block/connector/small_light/item",
            2 => "createaddition:block/connector/large/item",
            _ => "createaddition:item/redstone_relay",
        };
        let states: Vec<_> = specs
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let (x, y) = s.model_rotation();
                State {
                    properties: &props[i],
                    physical: if s.block == 1 && s.powered {
                        "minecraft:redstone_lamp[lit=true]"
                    } else {
                        "minecraft:andesite"
                    },
                    model: &models[i],
                    rotating_model: "",
                    x,
                    y,
                    orientation: [0.0, 0.0, 0.0, 1.0],
                    shape: &shapes[i],
                }
            })
            .collect();
        api.add_block(
            reg,
            &Block {
                id: IDS[block as usize],
                display_name: NAMES[block as usize],
                entity: IDS[block as usize],
                item_model,
                states: &states,
            },
            Some(place),
        )?;
        // CABlocks uses Create's stone (andesite) material for every
        // connector and relay; an emitting state must not change mining.
        api.set_block_material(
            reg,
            IDS[block as usize],
            &content::BlockMaterial {
                template: "minecraft:andesite",
                hardness: None,
                map_color: None,
            },
        )?;
    }
    let interaction = INTERACTION
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?;
    interaction.on_use_on_block(reg, use_spool)?;
    interaction.on_player_will_destroy(reg, player_destroy)?;
    let wrench = WRENCH.get().ok_or(RegistrationError::InvalidDefinition)?;
    let hooks = create_contraption::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for id in IDS {
        if !wrench.declare(id, wrench_pickup) {
            return Err(RegistrationError::InvalidDefinition);
        }
        if !hooks.declare(id, transform_wire_node, settle_wire_node) {
            return Err(RegistrationError::InvalidDefinition);
        }
    }
    let key = DATA
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .register(reg, "createaddition_wires")?;
    let _ = KEY.set(key);
    Ok(())
}
pub(crate) fn handles_state(state: u32) -> bool {
    states().contains_key(&state)
}
pub(crate) fn placement(args: Placement<'_>) -> Option<u32> {
    let mut spec = *states().get(&args.state)?;
    if spec.block == 3 {
        spec.vertical = args.face >= 2;
        spec.face = if spec.vertical {
            args.face
        } else {
            let look = [3, 4, 2, 5][((args.yaw / 90.0 + 0.5).floor() as i32 & 3) as usize];
            match (look, args.sneak) {
                (2, false) | (3, true) => 5,
                (3, false) | (2, true) => 4,
                (4, false) | (5, true) => 2,
                _ => 3,
            }
        };
    } else {
        // The host placement direction points from the new block to its
        // support, i.e. opposite the Java BlockPlaceContext clicked face.
        spec.face = args.face;
    }
    if can_survive(args.world, args.position, spec) != Some(true) {
        return None;
    }
    if spec.block != 3 {
        spec.mode = crate::machines::connector_mode(
            args.world,
            offset(args.position, spec.face),
            spec.face ^ 1,
        );
        if let Some(state) = actual(args.world, offset(args.position, spec.face))
            && let Some(name) = CONTENT.get()?.describe_state(state)
        {
            spec.girder = girder_variant(&name, args.face ^ 1);
        }
    }
    spec.state()
}
fn girder_variant(name: &str, face: u8) -> bool {
    let has = |key: &str| {
        name.split_once('[').is_some_and(|(_, p)| {
            p.trim_end_matches(']')
                .split(',')
                .any(|s| s == format!("{key}=true"))
        })
    };
    if name.starts_with("create:metal_girder[") {
        !((face == 1 && has("top"))
            || (face == 0 && has("bottom"))
            || (face >= 4 && has("x"))
            || ((2..4).contains(&face) && has("z")))
    } else if name.starts_with("create:metal_girder_encased_shaft[") {
        (face == 1 && !has("top")) || (face == 0 && !has("bottom"))
    } else {
        false
    }
}
struct Endpoint {
    spec: Spec,
    snapshot: EntitySnapshot,
    data: Compound,
    vertex: Vertex,
}
fn endpoint(world: World<'_>, p: BlockPos) -> Option<Endpoint> {
    let snapshot = world.entity_snapshot(pos(p))?;
    let spec = *states().get(&snapshot.state)?;
    let data = fastnbt::from_bytes::<Compound>(&snapshot.nbt).ok()?;
    let vertex = Vertex::from_entity(spec.kind(), spec.powered, p, &data)?;
    Some(Endpoint {
        spec,
        snapshot,
        data,
        vertex,
    })
}
fn commit(world: World<'_>, p: BlockPos, ep: &Endpoint, vertex: &Vertex) -> bool {
    let mut data = ep.data.clone();
    vertex.save_entity(p, &mut data);
    fastnbt::to_bytes(&data).is_ok_and(|nbt| world.compare_entity(pos(p), &ep.snapshot, &nbt))
}

fn transformed_node_data(spec: Spec, rotation: NodeRotation, data: &mut Compound) -> Option<()> {
    // The legacy format uses absolute world coordinates, which must have
    // been migrated while the source position was still known.
    if data.contains_key("node0") {
        return None;
    }
    let origin = BlockPos(0, 0, 0);
    let mut vertex = Vertex::from_entity(spec.kind(), spec.powered, origin, data)?;
    vertex.rotate_relative(origin, origin, rotation);
    vertex.save_entity(origin, data);
    Some(())
}

fn transform_wire_node(
    offer: create_contraption::Offer<'_>,
) -> Option<create_contraption::Replacement> {
    let spec = *states().get(&offer.state)?;
    let rotation = NodeRotation::from_create_turns(offer.axis, offer.turns)?;
    let mut data = fastnbt::from_bytes::<Compound>(offer.nbt).ok()?;
    transformed_node_data(spec, rotation, &mut data)?;
    let state = spec
        .transformed(offer.axis, offer.turns, rotation)
        .state()?;
    Some(create_contraption::Replacement {
        state,
        nbt: fastnbt::to_bytes(&data).ok()?,
    })
}

fn settle_wire_node(world: World<'_>, position: Pos, _positions: &[Pos]) {
    // Create only notifies after restoring every body entity. Observe the
    // full saved endpoints before the next tick prunes nonreciprocal links.
    let p = bp(position);
    if let Some(ep) = endpoint(world, p) {
        with_runtime(world, |r| {
            if r.healthy {
                r.observe(p, &ep);
            }
        });
    }
}
fn restore(world: World<'_>, p: BlockPos, old: &Endpoint, expected: &Vertex) -> bool {
    let Some(now) = endpoint(world, p) else {
        return false;
    };
    now.snapshot.incarnation == old.snapshot.incarnation
        && now.vertex.slots == expected.slots
        && commit(world, p, &now, &old.vertex)
}
#[derive(Default)]
struct Runtime {
    graph: WireGraph,
    loaded: BTreeMap<BlockPos, Spec>,
    saved: Vec<u8>,
    healthy: bool,
    previews: HashMap<i32, bool>,
}
type Dimensions = BTreeMap<String, ByteArray>;
fn dimensions(world: World<'_>) -> Option<Dimensions> {
    let api = DATA.get()?;
    let key = *KEY.get()?;
    match api.read(&world, key) {
        Some(bytes) => fastnbt::from_bytes(&bytes).ok(),
        None => Some(BTreeMap::new()),
    }
}
fn new_runtime(world: World<'_>) -> Runtime {
    let mut r = Runtime::default();
    let Some(dim) = world.dimension_id() else {
        return r;
    };
    let Some(all) = dimensions(world) else {
        moddedmc_api::error("createaddition wire graph: invalid dimension data");
        return r;
    };
    if let Some(bytes) = all.get(dim) {
        let bytes: Vec<u8> = bytes.iter().map(|b| *b as u8).collect();
        let Ok(graph) = WireGraph::load(&bytes) else {
            moddedmc_api::error("createaddition wire graph: invalid graph data");
            return r;
        };
        r.graph = graph;
        r.saved = bytes;
    }
    r.healthy = true;
    r
}
fn with_runtime<T>(world: World<'_>, f: impl FnOnce(&mut Runtime) -> T) -> T {
    let mut all = WORLDS.lock().unwrap_or_else(PoisonError::into_inner);
    f(all
        .get_or_insert_with(HashMap::new)
        .entry(world.id())
        .or_insert_with(|| new_runtime(world)))
}

/// The release reports this network's actual pushed FE for the current tick,
/// not its stored buffer or the connector's configured transfer limit.
pub(crate) fn connector_readout(world: World<'_>, position: Pos) -> Option<(&'static str, i32)> {
    let p = bp(position);
    let ep = endpoint(world, p)?;
    if ep.spec.block == 3 {
        return None;
    }
    let all = WORLDS.try_lock().ok()?;
    let r = all.as_ref()?.get(&world.id())?;
    if !r.healthy
        || r.loaded.get(&p) != Some(&ep.spec)
        || r.graph.vertex(p)?.slots != ep.vertex.slots
    {
        return None;
    }
    let (_, net) = r.graph.inspect_network(Port(p, 0))?;
    Some((MODES[ep.spec.mode as usize], net.pushed))
}

/// Match the release's first available socket selection, including -1
/// (input) when all four sockets in the focused bank are occupied.
pub(crate) fn relay_readout(
    world: World<'_>,
    position: Pos,
    hit: [f64; 3],
) -> Option<(&'static str, i32)> {
    let p = bp(position);
    let ep = endpoint(world, p)?;
    if ep.spec.block != 3 {
        return None;
    }
    let local = [
        hit[0] - f64::from(position.x),
        hit[1] - f64::from(position.y),
        hit[2] - f64::from(position.z),
    ];
    if !local.iter().all(|coord| coord.is_finite()) {
        return None;
    }
    let output = ep
        .spec
        .available_precise(&ep.vertex, local)
        .is_some_and(|slot| slot >= 4);
    let all = WORLDS.try_lock().ok()?;
    let r = all.as_ref()?.get(&world.id())?;
    if !r.healthy
        || r.loaded.get(&p) != Some(&ep.spec)
        || r.graph.vertex(p)?.slots != ep.vertex.slots
    {
        return None;
    }
    let (_, net) = r.graph.inspect_network(Port(p, u8::from(output)))?;
    Some((if output { "pull" } else { "push" }, net.pushed))
}
impl Runtime {
    fn observe(&mut self, p: BlockPos, ep: &Endpoint) {
        self.loaded.insert(p, ep.spec);
        self.graph.observe(p, ep.vertex.clone(), true);
    }
    fn persist(&mut self, world: World<'_>) {
        self.persist_checked(world);
    }
    fn persist_checked(&mut self, world: World<'_>) -> bool {
        if !self.healthy {
            return false;
        }
        if !self.graph.needs_save() {
            return true;
        }
        let Some(dim) = world.dimension_id() else {
            return false;
        };
        let Ok(bytes) = self.graph.save() else {
            return false;
        };
        if bytes == self.saved {
            self.graph.mark_saved();
            return true;
        }
        let Some(mut all) = dimensions(world) else {
            return false;
        };
        all.insert(
            dim.into(),
            ByteArray::new(bytes.iter().map(|b| *b as i8).collect()),
        );
        if let Ok(data) = fastnbt::to_bytes(&all)
            && DATA
                .get()
                .unwrap()
                .write(&world, *KEY.get().unwrap(), &data)
        {
            self.saved = bytes;
            self.graph.mark_saved();
            true
        } else {
            false
        }
    }
}
// The released connector exposes energy only on its support-facing side.
// Pull mode accepts passive input, push mode provides passive extraction.
pub(crate) fn passive_access(world: World<'_>, p: Pos, face: u8) -> Option<u8> {
    let spec = *states().get(&actual(world, p)?)?;
    let own_move = ACTIVE_ENDPOINT.with(|slot| slot.get() == Some((world.id(), p, face)));
    Some(passive_flags_with(
        spec,
        face,
        own_move || crate::config::get().connector_allow_passive_io,
    ))
}
fn passive_flags_with(spec: Spec, face: u8, allow_passive_io: bool) -> u8 {
    use moddedmc_api::services::stationary_energy::{EXTRACT, RECEIVE};
    if !allow_passive_io || spec.block == 3 || spec.face != face {
        0
    } else {
        match spec.mode {
            1 => RECEIVE,
            2 => EXTRACT,
            _ => 0,
        }
    }
}
pub(crate) fn passive_quote(
    world: World<'_>,
    p: Pos,
    face: u8,
    receive: bool,
) -> Option<(Pos, u32, i64)> {
    use moddedmc_api::services::stationary_energy::{EXTRACT, RECEIVE};
    if passive_access(world, p, face)? != if receive { RECEIVE } else { EXTRACT } {
        return None;
    }
    let ep = endpoint(world, bp(p))?;
    let worlds = WORLDS.try_lock().ok()?;
    let r = worlds.as_ref()?.get(&world.id())?;
    if !r.healthy || r.loaded.get(&bp(p)) != Some(&ep.spec) {
        return None;
    }
    let cached = r.graph.vertex(bp(p))?;
    if cached.kind != ep.vertex.kind || cached.slots != ep.vertex.slots {
        return None;
    }
    let (key, net) = r.graph.inspect_network(Port(bp(p), 0))?;
    let (input, output) = net.stored();
    let available = (if receive {
        net.max_buffer().wrapping_sub(input)
    } else {
        output
    })
    .min(ep.spec.limit(receive));
    Some((
        pos(key.0),
        u32::from(key.1) + 1,
        i64::from(available.max(0)),
    ))
}
pub(crate) fn passive_transfer(
    world: World<'_>,
    p: Pos,
    face: u8,
    amount: i32,
    receive: bool,
    simulate: bool,
) -> i32 {
    use moddedmc_api::services::stationary_energy::{EXTRACT, RECEIVE};
    let required = if receive { RECEIVE } else { EXTRACT };
    if amount <= 0 || passive_access(world, p, face) != Some(required) {
        return 0;
    }
    if simulate {
        let Some((_, _, available)) = passive_quote(world, p, face, receive) else {
            return 0;
        };
        let Some(ep) = endpoint(world, bp(p)) else {
            return 0;
        };
        return amount
            .min(ep.spec.limit(receive))
            .min(available.min(i64::from(i32::MAX)) as i32);
    }
    let Some(ep) = endpoint(world, bp(p)) else {
        return 0;
    };
    // Reject concurrent graph mutation; active foreign routes release this
    // lock before invoking the stationary service.
    let Ok(mut worlds) = WORLDS.try_lock() else {
        return 0;
    };
    let r = worlds
        .get_or_insert_with(HashMap::new)
        .entry(world.id())
        .or_insert_with(|| new_runtime(world));
    if !r.healthy {
        return 0;
    }
    r.observe(bp(p), &ep);
    let port = Port(bp(p), 0);
    let Some(net) = r.graph.network(port) else {
        return 0;
    };
    let before = net.clone();
    let amount = amount.min(ep.spec.limit(receive));
    let accepted = if receive {
        net.push(amount, simulate)
    } else {
        net.pull(amount, simulate)
    };
    if !simulate && accepted > 0 && !r.persist_checked(world) {
        if let Some(net) = r.graph.network(port) {
            *net = before;
        }
        return 0;
    }
    accepted
}
pub(crate) fn extract_to(
    world: World<'_>,
    p: Pos,
    face: u8,
    amount: i32,
    sink: moddedmc_api::services::stationary_energy::Sink<'_>,
) -> i64 {
    let Some((owner, slot, _)) = passive_quote(world, p, face, false) else {
        return 0;
    };
    let Some(before) = world.entity_snapshot(p) else {
        return 0;
    };
    let reserved = passive_transfer(world, p, face, amount, false, false);
    if reserved <= 0 {
        return 0;
    }
    let accepted = sink.accept(i64::from(reserved));
    let refund = reserved - accepted as i32;
    if refund > 0 {
        let restored = (|| {
            if world.entity_snapshot(p)?.incarnation != before.incarnation {
                return None;
            }
            let (current_owner, current_slot, _) = passive_quote(world, p, face, false)?;
            if (current_owner, current_slot) != (owner, slot) {
                return None;
            }
            let mut worlds = WORLDS.try_lock().ok()?;
            let r = worlds.as_mut()?.get_mut(&world.id())?;
            let port = Port(bp(p), 0);
            let net = r.graph.network(port)?;
            let previous = net.clone();
            if !net.refund_pull(refund) {
                return None;
            }
            if !r.persist_checked(world) {
                *r.graph.network(port)? = previous;
                return None;
            }
            Some(())
        })();
        if restored.is_none() {
            moddedmc_api::error("createaddition wire extraction refund failed");
        }
    }
    accepted
}
fn stack(id: &str, count: i32) -> Vec<u8> {
    fastnbt::to_bytes(&Compound::from([
        ("id".into(), Value::String(id.into())),
        ("count".into(), Value::Int(count)),
    ]))
    .unwrap_or_default()
}
fn drop_item(world: World<'_>, p: BlockPos, id: &str, count: i32) {
    if STACKS
        .get()
        .unwrap()
        .spawn(
            world,
            [p.0 as f64 + 0.5, p.1 as f64 + 0.5, p.2 as f64 + 0.5],
            [0.0, 0.1, 0.0],
            &stack(id, count),
        )
        .is_none()
    {
        moddedmc_api::error("createaddition failed to spawn wire/spool");
    }
}
fn spool_type(item: &str) -> Option<Option<WireType>> {
    if item == SPOOL {
        return Some(None);
    }
    [
        WireType::Copper,
        WireType::Gold,
        WireType::Electrum,
        WireType::Festive,
    ]
    .into_iter()
    .find(|w| w.spool() == item)
    .map(Some)
}
fn custom_data(data: &mut Compound) -> Option<&mut Compound> {
    let Value::Compound(components) = data
        .entry("components".into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    else {
        return None;
    };
    let Value::Compound(custom) = components
        .entry("minecraft:custom_data".into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    else {
        return None;
    };
    Some(custom)
}
fn selection(custom: &Compound) -> Option<(BlockPos, u8)> {
    let integer = |k: &str| match custom.get(k) {
        Some(Value::Int(n)) => Some(*n),
        _ => None,
    };
    Some((
        BlockPos(integer("x")?, integer("y")?, integer("z")?),
        u8::try_from(integer("node")?).ok()?,
    ))
}

fn preview_selection(item: &str, raw: &[u8]) -> Option<(WireType, BlockPos, u8)> {
    let wire = spool_type(item)??;
    let saved = fastnbt::from_bytes::<Compound>(raw).ok()?;
    let Value::Compound(components) = saved.get("components")? else {
        return None;
    };
    let Value::Compound(custom) = components.get("minecraft:custom_data")? else {
        return None;
    };
    let (pos, slot) = selection(custom)?;
    Some((wire, pos, slot))
}

fn held_previews(world: World<'_>) {
    const WIRE: &str = "createaddition:held_wire";
    const LIGHTS: [(&str, &str); 3] = [
        (
            "createaddition:held_wire_red",
            "createaddition:textures/wire/light_red.png",
        ),
        (
            "createaddition:held_wire_green",
            "createaddition:textures/wire/light_green.png",
        ),
        (
            "createaddition:held_wire_blue",
            "createaddition:textures/wire/light_blue.png",
        ),
    ];
    let (Some(&entities), Some(&meshes)) = (ENTITIES.get(), PRIVATE_MESHES.get()) else {
        return;
    };
    let mut previous = with_runtime(world, |r| std::mem::take(&mut r.previews));
    let mut next = HashMap::new();
    for player in entities.players(world) {
        let Some(Some((wire, p, slot, location))) = entities.with_entity(world, player, |entity| {
            let selected = entity.player_selected_slot()?;
            let item = entity.player_inventory_item(selected)?;
            // Avoid reading stack NBT for non-spool items.
            spool_type(&item)??;
            let raw = entity.player_inventory_stack(selected)?;
            let (wire, p, slot) = preview_selection(&item, &raw)?;
            Some((wire, p, slot, entity.view()?.position))
        }) else {
            continue;
        };
        let Some(ep) = endpoint(world, p) else {
            continue;
        };
        if slot >= ep.spec.kind().count() {
            continue;
        }
        let tip =
            crate::wire_visuals::endpoint(p, ep.spec.block, ep.spec.face, ep.spec.vertical, slot);
        let Some(geometry) = crate::wire_visuals::preview_geometry(
            p,
            tip,
            location,
            wire,
            crate::config::get().small_connector_wire_length,
        ) else {
            continue;
        };
        let texture = match wire {
            WireType::Copper => "createaddition:textures/wire/copper.png",
            WireType::Gold => "createaddition:textures/wire/gold.png",
            WireType::Electrum => "createaddition:textures/wire/electrum.png",
            WireType::Festive => "createaddition:textures/wire/festive.png",
        };
        let mesh = |texture, quads| Mesh {
            texture,
            origin: geometry.origin,
            color: 0xffffffff,
            ttl: 8,
            first_person_only: false,
            quads,
        };
        if !meshes.show(world, player, WIRE, &mesh(texture, &geometry.wire)) {
            continue;
        }
        let was_festive = previous.remove(&player).unwrap_or(false);
        let festive = wire == WireType::Festive;
        for ((key, texture), quads) in LIGHTS.into_iter().zip(&geometry.lights) {
            if festive && !quads.is_empty() {
                meshes.show(world, player, key, &mesh(texture, quads));
            } else if was_festive {
                meshes.clear(world, player, key);
            }
        }
        next.insert(player, festive);
    }
    for (player, festive) in previous {
        meshes.clear(world, player, WIRE);
        if festive {
            for (key, _) in LIGHTS {
                meshes.clear(world, player, key);
            }
        }
    }
    with_runtime(world, |r| r.previews = next);
}
fn clear_selection(data: &mut Compound) {
    if let Some(Value::Compound(c)) = data.get_mut("components") {
        c.remove("minecraft:custom_data");
    }
}
fn message(e: ConnectError) -> &'static str {
    match e {
        ConnectError::Invalid => "Invalid wire endpoint",
        ConnectError::Count => "No available wire slot",
        ConnectError::Long => "Wire is too long",
        ConnectError::Exists => "Wire already connected",
        ConnectError::RequiresHighCurrent => "Requires high current wire",
        ConnectError::NoConnection => "No wire connection",
    }
}
#[derive(Clone, Copy)]
enum WireSound {
    Linked,
    Removed,
    Rejected,
}
fn play_result(world: World<'_>, pos: BlockPos, result: WireSound) {
    let (id, pitch) = match result {
        WireSound::Linked => ("minecraft:block.note_block.xylophone", 1.0),
        WireSound::Removed => ("minecraft:block.note_block.xylophone", 0.5),
        WireSound::Rejected => ("minecraft:block.note_block.didgeridoo", 1.0),
    };
    // The release uses a client-local sound at the clicked block; the server
    // emits its stock-client equivalent through the native block sound API.
    if let Some(effects) = EFFECTS.get() {
        effects.play_sound(
            world,
            [f64::from(pos.0), f64::from(pos.1), f64::from(pos.2)],
            id,
            SOUND_BLOCKS,
            0.7,
            pitch,
        );
    }
}
fn use_spool(args: &mut UseOnBlock<'_>) -> UseResult {
    let Some(wire) = spool_type(args.item) else {
        return UseResult::Pass;
    };
    let b = bp(args.position);
    let Some(eb) = endpoint(args.world, b) else {
        return UseResult::Pass;
    };
    let Some(raw) = args.stack.read() else {
        return UseResult::Fail;
    };
    let Ok(mut held) = fastnbt::from_bytes::<Compound>(&raw) else {
        return UseResult::Fail;
    };
    let Some(custom) = custom_data(&mut held) else {
        return UseResult::Fail;
    };
    let selected = selection(custom);
    if selected.is_none() {
        if wire.is_none() && eb.vertex.slots.is_empty() {
            args.action_bar("No wire connection");
            play_result(args.world, b, WireSound::Rejected);
            return UseResult::Consume;
        }
        let Some(slot) = eb.spec.available(&eb.vertex, args.hit) else {
            return UseResult::Pass;
        };
        for (k, n) in [
            ("x", b.0),
            ("y", b.1),
            ("z", b.2),
            ("node", i32::from(slot)),
        ] {
            custom.insert(k.into(), Value::Int(n));
        }
        if fastnbt::to_bytes(&held).is_ok_and(|bytes| args.stack.write(&bytes)) {
            args.action_bar("Wire endpoint selected");
            return UseResult::Consume;
        }
        return UseResult::Fail;
    }
    let (a, sa) = selected.unwrap();
    clear_selection(&mut held);
    let Ok(cleared) = fastnbt::to_bytes(&held) else {
        return UseResult::Fail;
    };
    // Clear on every second click on a wire node, including rejected links.
    if !args.stack.write(&cleared) {
        return UseResult::Fail;
    }
    let Some(ea) = endpoint(args.world, a) else {
        args.action_bar("Invalid wire endpoint");
        play_result(args.world, b, WireSound::Rejected);
        return UseResult::Consume;
    };
    let mut pair = WireGraph::default();
    pair.observe(a, ea.vertex.clone(), true);
    pair.observe(b, eb.vertex.clone(), true);
    let result = if let Some(wire) = wire {
        pair.connect(
            a,
            sa,
            b,
            eb.spec.available(&eb.vertex, args.hit).unwrap_or(u8::MAX),
            wire,
        )
        .map(|_| SPOOL)
    } else {
        pair.disconnect(a, b).map(WireType::spool)
    };
    let refund = match result {
        Ok(id) => id,
        Err(e) => {
            args.action_bar(message(e));
            play_result(args.world, b, WireSound::Rejected);
            return UseResult::Consume;
        }
    };
    let va = pair.vertex(a).unwrap();
    let vb = pair.vertex(b).unwrap();
    if !commit(args.world, a, &ea, va) {
        args.action_bar("Wire endpoint changed");
        play_result(args.world, b, WireSound::Rejected);
        return UseResult::Consume;
    }
    if !commit(args.world, b, &eb, vb) {
        if !restore(args.world, a, &ea, va) {
            moddedmc_api::error("createaddition wire endpoint rollback failed");
        }
        args.action_bar("Wire endpoint changed");
        play_result(args.world, b, WireSound::Rejected);
        return UseResult::Consume;
    }
    if !args.creative {
        args.stack.shrink(1);
        if !args.give(&stack(refund, 1)) {
            drop_item(args.world, b, refund, 1);
        }
    }
    with_runtime(args.world, |r| {
        if let Some(e) = endpoint(args.world, a) {
            r.observe(a, &e);
        }
        if let Some(e) = endpoint(args.world, b) {
            r.observe(b, &e);
        }
        r.persist(args.world);
    });
    args.action_bar(if wire.is_some() {
        "Wire linked"
    } else {
        "Wire removed"
    });
    play_result(
        args.world,
        b,
        if wire.is_some() {
            WireSound::Linked
        } else {
            WireSound::Removed
        },
    );
    UseResult::Consume
}
fn disconnect(world: World<'_>, p: BlockPos) -> Option<Vec<WireType>> {
    let ep = endpoint(world, p)?;
    if ep.vertex.slots.is_empty() {
        return Some(Vec::new());
    }
    let mut empty = ep.vertex.clone();
    empty.slots.clear();
    if !commit(world, p, &ep, &empty) {
        return None;
    }
    for (&slot, end) in &ep.vertex.slots {
        if let Some(remote) = endpoint(world, end.other)
            && remote
                .vertex
                .slots
                .get(&end.slot)
                .is_some_and(|back| back.other == p && back.slot == slot)
        {
            let mut after = remote.vertex.clone();
            after.slots.remove(&end.slot);
            if !commit(world, end.other, &remote, &after) {
                moddedmc_api::error("createaddition wire remote removal failed");
            }
        }
    }
    with_runtime(world, |r| {
        if let Some(e) = endpoint(world, p) {
            r.observe(p, &e);
        }
        for end in ep.vertex.slots.values() {
            if let Some(e) = endpoint(world, end.other) {
                r.observe(end.other, &e);
            }
        }
        r.persist(world);
    });
    Some(ep.vertex.slots.values().map(|end| end.wire).collect())
}
fn cut(world: World<'_>, p: BlockPos, drop: bool) -> bool {
    let Some(wires) = disconnect(world, p) else {
        return false;
    };
    let connected = !wires.is_empty();
    if drop {
        for wire in wires {
            let (id, n) = wire.wire_drop();
            drop_item(world, p, id, i32::from(n));
        }
    }
    connected
}

fn cut_sound(world: World<'_>, p: Pos, sound: &str, base_pitch: f32) {
    if let Some(effects) = EFFECTS.get() {
        let jitter = ((RandomState::new().hash_one([p.x, p.y, p.z]) >> 48) as u16) as f32 / 65536.0;
        effects.play_sound(
            world,
            [p.x as f64 + 0.5, p.y as f64 + 0.5, p.z as f64 + 0.5],
            sound,
            SOUND_BLOCKS,
            1.0,
            base_pitch + 0.1 * jitter,
        );
    }
}

// IWireNode.dropWires(player): an empty spool in inventory is exchanged for
// each filled spool; otherwise return the released raw wire count. Guard the
// precise inventory preimage before granting the filled spool.
fn spend_empty_spool(world: World<'_>, player: Entity<'_>) -> bool {
    let Some(transactions) = TRANSACTIONS.get() else {
        return false;
    };
    for slot in (0..36).chain([40]) {
        if player.player_inventory_item(slot).as_deref() != Some(SPOOL) {
            continue;
        }
        let Some(before) = player.player_inventory_stack(slot) else {
            continue;
        };
        let Ok(mut tag) = fastnbt::from_bytes::<Compound>(&before) else {
            continue;
        };
        let Some(Value::Int(count)) = tag.get_mut("count") else {
            continue;
        };
        if *count <= 0 {
            continue;
        }
        *count -= 1;
        let after = if *count == 0 {
            Vec::new()
        } else {
            let Ok(after) = fastnbt::to_bytes(&tag) else {
                continue;
            };
            after
        };
        if transactions.compare(
            world,
            player,
            &[SlotEdit {
                slot,
                expected: &before,
                replacement: &after,
            }],
            None,
        ) {
            return true;
        }
    }
    false
}

fn wrench_pickup(world: World<'_>, player: Entity<'_>, position: Pos, creative: bool) -> bool {
    let p = bp(position);
    let Some(wires) = disconnect(world, p) else {
        return false;
    };
    if !creative {
        for wire in wires {
            let (id, count) = if spend_empty_spool(world, player) {
                (wire.spool(), 1)
            } else {
                let (id, n) = wire.wire_drop();
                (id, i32::from(n))
            };
            if !INTERACTION
                .get()
                .is_some_and(|interaction| interaction.give(player, &stack(id, count)))
            {
                drop_item(world, p, id, count);
            }
        }
    }
    true
}
fn player_destroy(args: &PlayerWillDestroy<'_>) {
    if let Some(spec) = states().get(&args.state)
        && cut(args.world, bp(args.position), !args.creative)
        && spec.block != 3
    {
        cut_sound(
            args.world,
            args.position,
            "minecraft:block.chain.break",
            2.0,
        );
    }
}
pub fn replaced(world: World<'_>, event: &ContentEvent) {
    if let Some(old) = states().get(&event.previous)
        && states()
            .get(&event.state)
            .is_none_or(|new| new.block != old.block)
        && event.reason != content::MOVED_STATE_CHANGED
    {
        cut(world, bp(event.position), true);
    }
}
pub fn use_block(args: &mut UseBlock<'_>) -> BlockUseResult {
    let Some(mut s) = states().get(&args.state).copied() else {
        return BlockUseResult::Pass;
    };
    let Some(raw) = args.stack.read() else {
        return BlockUseResult::Pass;
    };
    let Ok(data) = fastnbt::from_bytes::<Compound>(&raw) else {
        return BlockUseResult::Pass;
    };
    match data.get("id") {
        Some(Value::String(id)) if id == "minecraft:shears" && s.block != 3 => {
            if cut(args.world, bp(args.position), !args.creative) {
                cut_sound(
                    args.world,
                    args.position,
                    "minecraft:block.chain.break",
                    2.0,
                );
                cut_sound(
                    args.world,
                    args.position,
                    "minecraft:entity.sheep.shear",
                    1.0,
                );
            }
            BlockUseResult::Success
        }
        Some(Value::String(id)) if id == "create:wrench" && !args.sneaking && s.block != 3 => {
            if !args.player.is_some_and(|p| p.may_build()) {
                return BlockUseResult::Fail;
            }
            s.mode = match s.mode {
                0 => 1,
                1 => 2,
                _ => 0,
            };
            if let Some(state) = s.state() {
                if args.world.write(&[BlockUpdate {
                    position: args.position,
                    state,
                    flags: content::UPDATE_ALL,
                }]) != 1
                {
                    return BlockUseResult::Fail;
                }
                if let Some(effects) = EFFECTS.get() {
                    let p = args.position;
                    effects.play_sound(
                        args.world,
                        [f64::from(p.x), f64::from(p.y), f64::from(p.z)],
                        "minecraft:block.bone_block.hit",
                        SOUND_BLOCKS,
                        1.,
                        1.,
                    );
                }
            } else {
                return BlockUseResult::Fail;
            }
            BlockUseResult::Success
        }
        _ => BlockUseResult::Pass,
    }
}
fn redstone(world: World<'_>, p: Pos, s: Spec) -> bool {
    let sides = if s.vertical {
        [0, 1]
    } else if s.face < 4 {
        [4, 5]
    } else {
        [2, 3]
    };
    sides.into_iter().any(|side| {
        let adjacent = offset(p, side);
        world.signal(adjacent, if s.vertical { side ^ 1 } else { side }) > 0
            || actual(world, adjacent)
                .and_then(|id| CONTENT.get()?.describe_state(id))
                .is_some_and(|name| {
                    name.starts_with("minecraft:redstone_wire[")
                        && name
                            .split_once("power=")
                            .and_then(|(_, v)| v.split([',', ']']).next())
                            .and_then(|n| n.parse::<u8>().ok())
                            .is_some_and(|n| n > 0)
                })
    })
}

// The release's scheduled tick is not cancelled when a short input pulse
// ends. An unpowered relay always turns on when that tick executes.
fn relay_tick_power(powered: bool, input: bool) -> bool {
    !powered || input
}
fn can_survive(world: World<'_>, p: Pos, spec: Spec) -> Option<bool> {
    let support = if spec.block == 3 && !spec.vertical {
        0
    } else {
        spec.face
    };
    let backing = offset(p, support);
    let face = support ^ 1;
    if spec.block == 3 {
        return world.can_support_center(backing, face);
    }
    if crate::config::get().connector_ignore_face_check || world.center_support(backing, face)? {
        return Some(true);
    }
    Some(covers_connector_arm(
        &world.support_face_shape(backing, face)?,
        face,
    ))
}

fn covers_connector_arm(boxes: &[CollisionBox], face: u8) -> bool {
    // AbstractConnectorBlock.boxwe and boxsn; getFaceShape extrudes the normal.
    const ARMS: [([f64; 3], [f64; 3]); 2] =
        [([0., 7., 7.], [10., 9., 9.]), ([7., 7., 0.], [9., 9., 10.])];
    const EPSILON: f64 = 1.0e-7;
    let [x, y] = match face {
        0 | 1 => [0, 2],
        2 | 3 => [0, 1],
        _ => [1, 2],
    };
    ARMS.into_iter().any(|(min, max)| {
        let [left, right, bottom, top] = [min[x], max[x], min[y], max[y]].map(|v| v / 16.);
        let mut columns = vec![left, right];
        let mut rows = vec![bottom, top];
        for shape in boxes {
            columns.extend([shape.min[x], shape.max[x]].map(|v| v.clamp(left, right)));
            rows.extend([shape.min[y], shape.max[y]].map(|v| v.clamp(bottom, top)));
        }
        columns.sort_by(f64::total_cmp);
        rows.sort_by(f64::total_cmp);
        columns.windows(2).all(|column| {
            column[1] - column[0] <= EPSILON
                || rows.windows(2).all(|row| {
                    row[1] - row[0] <= EPSILON
                        || boxes.iter().any(|shape| {
                            shape.min[x] <= column[0] + EPSILON
                                && shape.max[x] >= column[1] - EPSILON
                                && shape.min[y] <= row[0] + EPSILON
                                && shape.max[y] >= row[1] - EPSILON
                        })
                })
        })
    })
}
pub fn tick(world: World<'_>, tick: u64, events: &[ContentEvent]) {
    // The host dispatches content callbacks even while /tick freeze is
    // active. Scheduled redstone transitions follow the world game clock.
    let game_time = world.game_time();
    // Destruction invokes replacement and disconnect callbacks, so do this
    // before taking the wire graph lock.
    for event in events {
        if event.reason != content::NEIGHBOR_CHANGED {
            continue;
        }
        if let Some(state) = actual(world, event.position)
            && let Some(spec) = states().get(&state).copied()
            && can_survive(world, event.position, spec) == Some(false)
        {
            // Like the release, unlink while the old block entity is still
            // addressable. The replacement callback sees no remaining wires.
            if let Some(wires) = disconnect(world, bp(event.position)) {
                for wire in wires {
                    let (id, count) = wire.wire_drop();
                    drop_item(world, bp(event.position), id, i32::from(count));
                }
                world.destroy(event.position, true);
            }
        }
    }
    let loaded = with_runtime(world, |r| {
        if !r.healthy {
            return Vec::new();
        }
        for event in events {
            let p = bp(event.position);
            if event.reason == content::UNLOADED {
                r.loaded.remove(&p);
                r.graph.unload(p);
                continue;
            }
            if event.reason == content::NEIGHBOR_CHANGED {
                if let Some(now) = game_time
                    && let Some(spec) = actual(world, event.position)
                        .and_then(|state| states().get(&state).copied())
                    && spec.block == 3
                    && redstone(world, event.position, spec) != spec.powered
                {
                    if r.graph.vertex(p).is_none()
                        && let Some(ep) = endpoint(world, p)
                    {
                        r.observe(p, &ep);
                    }
                    r.graph.schedule_relay(p, now.saturating_add(2));
                }
                continue;
            }
            if !matches!(
                event.reason,
                content::STATE_CHANGED | content::MOVED_STATE_CHANGED | content::LOADED
            ) {
                continue;
            }
            if !states().contains_key(&event.previous) && !states().contains_key(&event.state) {
                continue;
            }
            if states()
                .get(&event.previous)
                .is_some_and(|old| old.block == 3)
                && states().get(&event.state).is_none_or(|new| new.block != 3)
            {
                r.graph.clear_relay_tick(p);
            }
            if let Some(ep) = endpoint(world, p) {
                // The Java release migrates absolute legacy node NBT during
                // load. Persist the relative form before it can be captured
                // by a Create contraption, whose snapshot omits source XYZ.
                if ep.data.contains_key("node0") {
                    commit(world, p, &ep, &ep.vertex);
                }
                r.observe(p, &ep);
                if event.reason == content::STATE_CHANGED
                    && ep.spec.block == 3
                    && states()
                        .get(&event.previous)
                        .is_none_or(|old| old.block != 3)
                    && let Some(now) = game_time
                    && redstone(world, event.position, ep.spec) != ep.spec.powered
                {
                    r.graph.schedule_relay(p, now.saturating_add(1));
                }
            } else if actual(world, event.position).is_some_and(|id| !states().contains_key(&id)) {
                r.loaded.remove(&p);
                r.graph.mark_missing(p);
            }
        }
        // Resolve only loaded positions; a missing chunk is not a missing node.
        for p in r.graph.next_unresolved(16) {
            if let Some(ep) = endpoint(world, p) {
                r.observe(p, &ep);
            } else if actual(world, pos(p)).is_some_and(|id| !states().contains_key(&id)) {
                r.graph.mark_missing(p);
            }
        }
        for (p, slot, end) in r.graph.prune_dangling() {
            if let Some(ep) = endpoint(world, p)
                && ep.vertex.slots.get(&slot) == Some(&end)
            {
                let mut after = ep.vertex.clone();
                after.slots.remove(&slot);
                if commit(world, p, &ep, &after)
                    && let Some(ep) = endpoint(world, p)
                {
                    r.observe(p, &ep);
                }
            }
        }
        r.graph.tick();
        r.loaded.keys().copied().collect::<Vec<_>>()
    });
    for p in loaded {
        let active = with_runtime(world, |r| {
            let s = r.loaded.get_mut(&p)?;
            if s.block == 3 {
                if game_time.is_some_and(|now| r.graph.relay_due(p).is_some_and(|due| now >= due)) {
                    let powered = relay_tick_power(s.powered, redstone(world, pos(p), *s));
                    let mut next = *s;
                    next.powered = powered;
                    if next == *s
                        || next.state().is_some_and(|state| {
                            world.write(&[BlockUpdate {
                                position: pos(p),
                                state,
                                flags: content::UPDATE_CLIENTS,
                            }]) == 1
                        })
                    {
                        *s = next;
                        r.graph.set_powered(p, powered);
                        r.graph.clear_relay_tick(p);
                    }
                }
                return None;
            }
            let net = r.graph.network(Port(p, 0))?;
            if s.block == 1 {
                net.demand(1);
                let has = net.pull(
                    crate::config::get().small_light_connector_consumption,
                    false,
                ) > 0;
                if let Some(ep) = endpoint(world, p) {
                    let mut data = ep.data;
                    let before = match data.get("tick_toggle_timer") {
                        Some(Value::Int(n)) => *n,
                        _ => 0,
                    };
                    let threshold = 10
                        + (p.0
                            .wrapping_mul(31)
                            .wrapping_add(p.1.wrapping_mul(45))
                            .wrapping_add(p.2.wrapping_mul(33))
                            .wrapping_abs()
                            % 7)
                            * 3;
                    let after = before
                        .saturating_add(if has { 1 } else { -1 })
                        .clamp(-threshold, threshold);
                    data.insert("tick_toggle_timer".into(), Value::Int(after));
                    if let Ok(bytes) = fastnbt::to_bytes(&data)
                        && world.compare_entity(pos(p), &ep.snapshot, &bytes)
                    {
                        let mut next = *s;
                        if after >= threshold {
                            next.powered = true;
                        } else if after <= -threshold {
                            next.powered = false;
                        }
                        if next != *s
                            && let Some(state) = next.state()
                            && world.write(&[BlockUpdate {
                                position: pos(p),
                                state,
                                flags: content::UPDATE_ALL,
                            }]) == 1
                        {
                            *s = next;
                        }
                    }
                }
            }
            let adjacent = offset(pos(p), s.face);
            if matches!(s.mode, 1 | 2)
                && let Some(other) = actual(world, adjacent).and_then(|id| states().get(&id))
                && other.block != 3
            {
                // Adjacent connectors share the same runtime lock. Their
                // passive capability must be serviced directly by the graph.
                if crate::config::get().connector_allow_passive_io && other.face == s.face ^ 1 {
                    let here = Port(p, 0);
                    let there = Port(bp(adjacent), 0);
                    let limit = match (s.mode, other.mode) {
                        (1, 2) => s.limit(true).min(other.limit(false)),
                        (2, 1) => s.limit(false).min(other.limit(true)),
                        _ => 0,
                    };
                    match (s.mode, other.mode) {
                        (1, 2) if limit > 0 => {
                            r.graph.transfer_between(there, here, limit, false);
                        }
                        (2, 1) if limit > 0 => {
                            r.graph.transfer_between(here, there, limit, true);
                        }
                        _ => {}
                    }
                }
                return None;
            }
            matches!(s.mode, 1 | 2).then_some((*s, adjacent))
        });
        let Some((s, adjacent)) = active else {
            continue;
        };
        // The service can route back into a different network in this DLL.
        // Never hold the graph lock across simulation or settlement.
        if s.mode == 1 {
            with_active_endpoint(world, pos(p), s.face, || {
                crate::machines::move_energy(
                    world,
                    adjacent,
                    s.face ^ 1,
                    pos(p),
                    s.face,
                    s.limit(true),
                )
            });
        } else {
            let demand = crate::machines::endpoint_transfer(
                world,
                adjacent,
                s.face ^ 1,
                s.limit(false),
                true,
                true,
            );
            let amount = with_runtime(world, |r| {
                if r.loaded.get(&p) != Some(&s) {
                    return 0;
                }
                r.graph.network(Port(p, 0)).map_or(0, |net| {
                    let requested = net.demand(demand);
                    net.pull(requested, true)
                })
            });
            with_active_endpoint(world, pos(p), s.face, || {
                crate::machines::move_energy(world, pos(p), s.face, adjacent, s.face ^ 1, amount)
            });
        }
    }
    with_runtime(world, |r| {
        r.persist(world);
        // The projection is not authoritative graph state. Reconcile at 2Hz
        // and never force unloaded chunks or draw unverified one-sided links.
        if tick.is_multiple_of(10) {
            let mut edges = Vec::new();
            for (&p, spec) in &r.loaded {
                let Some(vertex) = r.graph.vertex(p) else {
                    continue;
                };
                for (&slot, end) in &vertex.slots {
                    let a = Port(p, slot);
                    let b = Port(end.other, end.slot);
                    if a >= b {
                        continue;
                    }
                    let Some(remote) = r.loaded.get(&end.other) else {
                        continue;
                    };
                    if !r
                        .graph
                        .vertex(end.other)
                        .and_then(|v| v.slots.get(&end.slot))
                        .is_some_and(|back| {
                            back.other == p && back.slot == slot && back.wire == end.wire
                        })
                    {
                        continue;
                    }
                    let tips = [
                        crate::wire_visuals::endpoint(
                            p,
                            spec.block,
                            spec.face,
                            spec.vertical,
                            slot,
                        ),
                        crate::wire_visuals::endpoint(
                            end.other,
                            remote.block,
                            remote.face,
                            remote.vertical,
                            end.slot,
                        ),
                    ];
                    edges.push(((a, b), end.wire, tips));
                }
            }
            crate::wire_visuals::tick(world, edges);
        }
    });
    if tick.is_multiple_of(5) {
        held_previews(world);
    }
}

pub(crate) fn inspect(world: World<'_>, p: Pos, command: &moddedmc_api::Command<'_>) -> i32 {
    let Some(ep) = endpoint(world, bp(p)) else {
        command.reply("No loaded wire connector");
        return 0;
    };
    with_runtime(world, |r| {
        let adjacent = offset(p, ep.spec.face);
        let (input, output) = r
            .graph
            .network(Port(bp(p), 0))
            .map_or((0, 0), |n| n.stored());
        command.reply(&format!(
            "createaddition wire {} nodes={} healthy={} input={} output={} adjacent_mode={}",
            ep.spec.props(),
            ep.vertex.slots.len(),
            r.healthy,
            input,
            output,
            crate::machines::connector_mode(world, adjacent, ep.spec.face ^ 1),
        ));
    });
    1
}

pub(crate) fn admin(world: World<'_>, tag: u64, command: &moddedmc_api::Command<'_>) -> i32 {
    with_runtime(world, |r| {
        if !r.healthy {
            command.reply("This dimension has no readable wire graph");
            return 0;
        }
        match tag {
            4 => {
                let (nodes, loaded, checked, networks) = r.graph.stats();
                command.reply(&format!(
                    "{nodes} wire nodes ({loaded} loaded, {checked} checked against the world), {networks} networks, {} positions waiting for loaded chunks",
                    r.graph.unresolved().len()
                ));
                1
            }
            5 => {
                let count = r.graph.verify_all();
                command.reply(&format!(
                    "Checking {count} wire nodes against the world (loaded chunks only)"
                ));
                i32::try_from(count).unwrap_or(i32::MAX)
            }
            6 => {
                let positions: std::collections::BTreeSet<_> = r
                    .graph
                    .positions()
                    .chain(r.loaded.keys().copied())
                    .collect();
                let mut observations = Vec::new();
                let mut loaded = BTreeMap::new();
                for p in positions {
                    if let Some(ep) = endpoint(world, p) {
                        loaded.insert(p, ep.spec);
                        observations.push((p, ep.vertex));
                    } else if !actual(world, pos(p)).is_some_and(|id| !states().contains_key(&id)) {
                        command.reply(
                            "Cannot rebuild the wire graph until all saved nodes are readable",
                        );
                        return 0;
                    }
                }
                if !r.graph.rebuild_loaded(observations) {
                    command.reply(
                        "Cannot rebuild the wire graph without unresolved nodes or lost buffers",
                    );
                    return 0;
                }
                r.loaded = loaded;
                if !r.persist_checked(world) {
                    command.reply("Rebuilt the wire graph, but could not save it");
                    return 0;
                }
                command.reply("Rebuilt the wire graph");
                1
            }
            _ => 0,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connector_wall_arm_can_span_multiple_support_boxes() {
        let mut shapes = [
            CollisionBox {
                min: [7. / 16., 7. / 16., 0.],
                max: [8. / 16., 9. / 16., 1.],
            },
            CollisionBox {
                min: [8. / 16., 7. / 16., 0.],
                max: [9. / 16., 9. / 16., 1.],
            },
        ];
        assert!(covers_connector_arm(&shapes, 2));
        let top_face = shapes.map(|shape| CollisionBox {
            min: [shape.min[0], 0., shape.min[1]],
            max: [shape.max[0], 1., shape.max[1]],
        });
        assert!(!covers_connector_arm(&top_face, 1));
        shapes[1].min[0] = 8.5 / 16.;
        assert!(!covers_connector_arm(&shapes, 2));
    }

    #[test]
    fn scheduled_relay_tick_preserves_release_short_pulse_behavior() {
        assert!(relay_tick_power(false, false));
        assert!(relay_tick_power(false, true));
        assert!(!relay_tick_power(true, false));
        assert!(relay_tick_power(true, true));
    }
    #[test]
    fn stable_state_budget_and_relay_selection() {
        assert_eq!((0..4).map(|i| specs(i).len()).sum::<usize>(), 208);
        let mut s = specs(3)[0];
        let vertex = Vertex::new(NodeKind::Relay, false);
        assert_eq!(s.available(&vertex, [0.25, 0.5, 0.25]), Some(4));
        assert_eq!(s.available(&vertex, [0.25, 0.5, 0.75]), Some(0));
        s.vertical = true;
        assert_eq!(s.available(&vertex, [0.25, 0.5, 0.75]), Some(4));
    }

    #[test]
    fn relay_selection_uses_exact_hit_and_release_socket_order() {
        let mut vertex = Vertex::new(NodeKind::Relay, false);
        for vertical in [false, true] {
            for face in 2..=5 {
                let s = Spec {
                    face,
                    vertical,
                    ..specs(3)[0]
                };
                let (axis, lower_is_output) = match (vertical, face) {
                    (false, 2) => (2, true),
                    (false, 3) => (2, false),
                    (false, 4) => (0, true),
                    (false, _) => (0, false),
                    (true, 2) => (0, true),
                    (true, 3) => (0, false),
                    (true, 4) => (2, false),
                    (true, _) => (2, true),
                };
                let mut hit = [0.5; 3];
                hit[axis] = 0.5 - 1e-10;
                assert_eq!(
                    s.available_precise(&vertex, hit),
                    Some(if lower_is_output { 4 } else { 0 })
                );
                hit[axis] = 0.5 + 1e-10;
                assert_eq!(
                    s.available_precise(&vertex, hit),
                    Some(if lower_is_output { 0 } else { 4 })
                );
                hit[axis] = 0.5;
                assert_eq!(s.available_precise(&vertex, hit), Some(0));
            }
        }
        let s = specs(3)[0];
        for slot in 4..8 {
            assert_eq!(s.available_precise(&vertex, [0.5, 0.5, 0.25]), Some(slot));
            vertex.slots.insert(
                slot,
                crate::wire_graph::WireEnd {
                    other: BlockPos(i32::from(slot), 0, 0),
                    slot: 0,
                    wire: WireType::Copper,
                },
            );
        }
        assert_eq!(s.available_precise(&vertex, [0.5, 0.5, 0.25]), None);
    }
    #[test]
    fn settlement_rotates_relative_nodes_and_preserves_modes_and_payload() {
        let spec = specs(0)
            .into_iter()
            .find(|s| s.face == 4 && s.mode == 2 && s.girder)
            .unwrap();
        let rotation = NodeRotation::from_create_turns(1, 1).unwrap();
        let next = spec.transformed(1, 1, rotation);
        assert_eq!(next, Spec { face: 3, ..spec });
        let mut data = fastnbt::nbt!({
            "nodes": [{"id": 0i32, "other": 2i32, "type": 0i32, "x": -1i32, "y": 0i32, "z": -1i32}],
            "unrelated": 42i32
        });
        let Value::Compound(ref mut data) = data else {
            panic!("compound")
        };
        transformed_node_data(spec, rotation, data).unwrap();
        let origin = BlockPos(100, 80, -120);
        let node = Vertex::from_entity(next.kind(), next.powered, origin, data).unwrap();
        assert_eq!(node.slots[&0].other, BlockPos(99, 80, -119));
        assert_eq!(node.slots[&0].slot, 2);
        assert_eq!(node.slots[&0].wire, WireType::Copper);
        assert_eq!(data["unrelated"], Value::Int(42));
        let relay = specs(3)
            .into_iter()
            .find(|s| s.face == 2 && s.vertical && s.powered)
            .unwrap();
        assert_eq!(relay.transformed(0, 1, NodeRotation::X270), relay);
        assert_eq!(relay.transformed(1, 1, rotation), Spec { face: 4, ..relay });
        data.insert("node0".into(), Value::Int(1));
        assert!(transformed_node_data(spec, rotation, data).is_none());
    }
    #[test]
    fn passive_capability_only_exposes_support_face_and_mode() {
        use moddedmc_api::services::stationary_energy::{EXTRACT, RECEIVE};
        for block in 0..4 {
            for spec in specs(block) {
                for face in 0..6 {
                    let expected = match (spec.block, spec.mode, spec.face == face) {
                        (0..=2, 1, true) => RECEIVE,
                        (0..=2, 2, true) => EXTRACT,
                        _ => 0,
                    };
                    assert_eq!(passive_flags_with(spec, face, true), expected);
                }
            }
        }
    }
    #[test]
    fn connector_limits_use_configured_input_and_output_rates() {
        let settings = crate::config::parse(
            &toml::from_str(include_str!(
                "../../../tests/fixtures/createaddition-network-config/createaddition-common.toml"
            ))
            .unwrap(),
        );
        let small = specs(0)[0];
        let large = specs(2)[0];
        assert_eq!(small.limit_with(true, &settings), 250);
        assert_eq!(small.limit_with(false, &settings), 350);
        assert_eq!(large.limit_with(true, &settings), 6000);
        assert_eq!(large.limit_with(false, &settings), 7000);
    }
    #[test]
    fn passive_io_setting_disables_both_directions() {
        use moddedmc_api::services::stationary_energy::RECEIVE;
        let spec = specs(0).into_iter().find(|spec| spec.mode == 1).unwrap();
        assert_eq!(passive_flags_with(spec, spec.face, true), RECEIVE);
        assert_eq!(passive_flags_with(spec, spec.face, false), 0);
    }
    #[test]
    fn spool_selection_keeps_other_components_until_second_click() {
        let mut data = Compound::new();
        let custom = custom_data(&mut data).unwrap();
        for (k, v) in [("x", -100), ("y", 64), ("z", 33), ("node", 7)] {
            custom.insert(k.into(), Value::Int(v));
        }
        assert_eq!(selection(custom), Some((BlockPos(-100, 64, 33), 7)));
        clear_selection(&mut data);
        assert_eq!(selection(custom_data(&mut data).unwrap()), None);
    }

    #[test]
    fn held_preview_requires_a_filled_selected_spool_and_valid_metadata() {
        let mut data = Compound::new();
        for (k, v) in [("x", 11), ("y", 64), ("z", -3), ("node", 2)] {
            custom_data(&mut data)
                .unwrap()
                .insert(k.into(), Value::Int(v));
        }
        let raw = fastnbt::to_bytes(&data).unwrap();
        assert_eq!(
            preview_selection(WireType::Gold.spool(), &raw),
            Some((WireType::Gold, BlockPos(11, 64, -3), 2))
        );
        assert_eq!(preview_selection(SPOOL, &raw), None);
        assert_eq!(preview_selection("minecraft:stick", &raw), None);
        assert_eq!(preview_selection(WireType::Gold.spool(), &[0]), None);
        clear_selection(&mut data);
        assert_eq!(
            preview_selection(WireType::Gold.spool(), &fastnbt::to_bytes(&data).unwrap()),
            None
        );
    }
}
