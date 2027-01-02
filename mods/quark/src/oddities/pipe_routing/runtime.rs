//! Native pipe transport. Each ownership change uses the host's exact-image
//! transaction rather than an insert followed by a separately saved debit.
use super::{Connection, Face, PipeState, Progress, Transit, connections};
use crate::{CONTENT, IDENTITY, world_generation::JavaRandom};
use fastnbt::{ByteArray, IntArray, Value};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{self, CollisionBox, ItemDisplay, ShapeBox},
    block_output::{self, ArchiveDrops, ArchiveEdit, BlockOutputs, PositionedBlockOutput},
    block_physics::BlockPhysics,
    containers::{
        self, ContainerItemPlans, Containers, GroundBlockEntityInsert, MixedItemTransfer,
    },
    content::{
        Block, BlockMaterial, Content, ContentEvent, EntitySnapshot, Placement, State, World,
        WorldExtension,
    },
    effects::{self, Effects, ParticleOption},
    entities::{self, Entities, EntitiesExtension},
    interaction::{self, BlockUseResult, InteractionExtension, UseBlock},
    item_input::{HopperTransfer, Offer},
    multi_entity_cas::{self, MultiCellPlayerReplacement, MultiEntityCas, Participant},
    player_transactions::{BlockEntityEdit, SlotEdit},
    resources, saved_data,
    stacks::{self, Displays, GroundEntities, ItemStacks, StacksExtension},
};
use std::{
    cell::Cell,
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock},
};

pub(crate) const PIPE: &str = "quark:pipe";
pub(crate) const ENCASED: &str = "quark:encased_pipe";
const NAMES: [&str; 6] = ["down", "up", "north", "south", "west", "east"];
const EMPTY: ShapeBox = ShapeBox {
    min: [5, 5, 5],
    max: [11, 11, 11],
};

struct Settings {
    speed: i32,
    max_items: usize,
    encased: bool,
    render: bool,
    sounds: bool,
    vibrations: bool,
}

struct Host {
    settings: Settings,
    containers: Containers,
    plans: ContainerItemPlans,
    mixed: MixedItemTransfer,
    multi: MultiEntityCas,
    conversion: MultiCellPlayerReplacement,
    output: PositionedBlockOutput,
    breaks: BlockOutputs,
    saved: saved_data::SavedData,
    archive_drops: ArchiveDrops,
    ground: GroundEntities,
    capture: GroundBlockEntityInsert,
    entities: Entities,
    stacks: ItemStacks,
    displays: Displays,
    effects: Effects,
}
static HOST: OnceLock<Host> = OnceLock::new();
static OVERFLOW_KEY: OnceLock<saved_data::Key> = OnceLock::new();
type OverflowBatch = HashMap<String, Value>;
type OverflowArchive = HashMap<String, Vec<OverflowBatch>>;
type PendingDrop = (&'static str, Pos, Vec<Vec<u8>>);
static PENDING_DROPS: LazyLock<Mutex<Vec<PendingDrop>>> = LazyLock::new(Mutex::default);
static HAS_PENDING_DROPS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
thread_local! {
    static PIPE_REPLACEMENT_HANDLED: Cell<bool> = const { Cell::new(false) };
}
#[derive(Default)]
struct Visual {
    items: Vec<(i32, Vec<u8>)>,
    flares: [Option<(i32, Connection, bool)>; 6],
}
type Loaded = HashMap<(&'static str, Pos), Visual>;
static LOADED: LazyLock<Mutex<Loaded>> = LazyLock::new(Mutex::default);
static HAS_LOADED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static OVERFLOW_EMPTY_WORLD: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(usize::MAX);

fn enabled(resources: resources::Resources) -> bool {
    super::super::enabled(resources)
        && super::super::flag(super::super::config("pipes.json").as_ref(), "enabled", true)
}

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    if !enabled(resources::require()?) {
        return Ok(());
    }
    let cfg = super::super::config("pipes.json");
    let flag = |name| super::super::flag(cfg.as_ref(), name, true);
    let number = |name, default| {
        cfg.as_ref()
            .and_then(|v| v.get(name)?.as_u64())
            .unwrap_or(default)
    };
    let settings = Settings {
        speed: (number("pipeSpeed", 5).clamp(2, (i32::MAX / 2) as u64) as i32) * 2,
        max_items: number("maxPipeItems", 16).min(usize::MAX as u64) as usize,
        encased: flag("enableEncasedPipes"),
        render: flag("renderPipeItems"),
        sounds: flag("doPipesWhoosh"),
        vibrations: flag("emitVibrations"),
    };
    for ext in [
        WorldExtension::ContentEntityTransaction,
        WorldExtension::Dimension,
        WorldExtension::GameTime,
        WorldExtension::Random,
        WorldExtension::FluidId,
        WorldExtension::CollisionShape,
        WorldExtension::NeighborSignal,
        WorldExtension::CompareState,
        WorldExtension::ComparatorOutputUpdate,
    ] {
        content.require_extension(ext)?;
    }
    content.require_multipart_model()?;
    content.require_state_shapes()?;
    content.require_glass_render()?;
    content.require_dynamic_comparator_output()?;
    content.require_replaced()?;
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::Movement)?;
    interaction::require()?.require_extension(InteractionExtension::BlockUse)?;
    let breaks = block_output::require()?;
    breaks.require_break_drops()?;
    let stacks = stacks::require()?;
    stacks.require_extension(StacksExtension::RegistryId)?;
    let effects = effects::require()?;
    effects.require_particle_options()?;
    effects.require_game_events()?;
    moddedmc_api::item_input::require()?.require_hopper_transfer()?;
    let _ = HOST.set(Host {
        settings,
        containers: containers::require()?,
        plans: containers::require_item_plans()?,
        mixed: containers::require_ticking_mixed_item_transfer()?,
        multi: multi_entity_cas::require()?,
        conversion: multi_entity_cas::require_player_replacement()?,
        output: block_output::require_positioned()?,
        breaks,
        saved: saved_data::require()?,
        archive_drops: block_output::require_archive_drops()?,
        ground: stacks::require_ground_entities()?,
        capture: containers::require_ground_block_entity_insert()?,
        entities,
        stacks,
        displays: stacks::require_displays()?,
        effects,
    });
    Ok(())
}

pub(crate) fn active_ids() -> &'static [&'static str] {
    match HOST.get() {
        Some(host) if host.settings.encased => &[PIPE, ENCASED],
        Some(_) => &[PIPE],
        None => &[],
    }
}

fn shape(mask: u8) -> Vec<ShapeBox> {
    let mut result = vec![EMPTY];
    for face in Face::ALL {
        if mask & (1 << face as u8) == 0 {
            continue;
        }
        let mut side = EMPTY;
        for (axis, step) in face.step().into_iter().enumerate() {
            if step < 0 {
                side.min[axis] = 0;
            }
            if step > 0 {
                side.max[axis] = 16;
            }
        }
        result.push(side);
    }
    result
}

fn properties(mask: u8, wet: Option<bool>) -> String {
    let mut result = NAMES
        .iter()
        .enumerate()
        .map(|(i, name)| format!("{name}={}", mask & (1 << i) != 0))
        .collect::<Vec<_>>();
    if let Some(wet) = wet {
        result.push(format!("waterlogged={wet}"));
    }
    result.join(",")
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    reg: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let resources = resources::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for id in [PIPE, ENCASED] {
        if !active_ids().contains(&id) {
            resources.disable_pack_item(reg, id)?;
            resources.disable_pack_resource(
                reg,
                &format!(
                    "quark:loot_table/blocks/{}.json",
                    id.trim_start_matches("quark:")
                ),
            )?;
            continue;
        }
        let encased = id == ENCASED;
        let variants: Vec<_> = (0..64)
            .flat_map(|mask| {
                (0..if encased { 1 } else { 2 }).map(move |wet| {
                    (
                        properties(mask, (!encased).then_some(wet != 0)),
                        wet != 0,
                        if encased { Vec::new() } else { shape(mask) },
                    )
                })
            })
            .collect();
        let states: Vec<_> = variants
            .iter()
            .map(|(properties, wet, boxes)| State {
                properties,
                physical: if encased {
                    "minecraft:glass"
                } else if *wet {
                    "minecraft:stone_slab[type=bottom,waterlogged=true]"
                } else {
                    "minecraft:stone_slab[type=bottom,waterlogged=false]"
                },
                model: if encased {
                    "minecraft:block/glass"
                } else {
                    "quark:block/pipe_center_side"
                },
                rotating_model: "",
                x: 0,
                y: 0,
                orientation: IDENTITY,
                shape: boxes,
            })
            .collect();
        content.add_block(
            reg,
            &Block {
                id,
                display_name: if encased { "Encased Pipe" } else { "Pipe" },
                entity: PIPE,
                item_model: if encased {
                    "quark:item/encased_pipe"
                } else {
                    "quark:item/pipe"
                },
                states: &states,
            },
            Some(crate::place_block),
        )?;
        content.set_multipart_model(reg, id)?;
        if encased {
            content.set_glass_render(reg, id, false)?;
        }
        content.set_block_material(
            reg,
            id,
            &BlockMaterial {
                template: if encased {
                    "minecraft:glass"
                } else {
                    "minecraft:copper_block"
                },
                hardness: None,
                map_color: None,
            },
        )?;
        physics.set(
            reg,
            id,
            3.0,
            10.0,
            false,
            if encased {
                "minecraft:glass"
            } else {
                "minecraft:copper_block"
            },
        )?;
        if !encased {
            for (properties, _, boxes) in &variants {
                let collision: Vec<_> = boxes
                    .iter()
                    .map(|b| CollisionBox {
                        min: b.min.map(|v| f64::from(v) / 16.0),
                        max: b.max.map(|v| f64::from(v) / 16.0),
                    })
                    .collect();
                content.set_state_shapes(
                    reg,
                    &format!("{id}[{properties}]"),
                    &collision,
                    &collision,
                    None,
                )?;
            }
        }
    }
    for (recipe, active) in [
        ("pipe", active_ids().contains(&PIPE)),
        ("encased_pipe", active_ids().contains(&ENCASED)),
        ("encased_pipe_revert", active_ids().contains(&ENCASED)),
    ] {
        if !active {
            resources.disable_pack_resource(
                reg,
                &format!("quark:recipe/oddities/crafting/{recipe}.json"),
            )?;
            resources.disable_pack_resource(
                reg,
                &format!("quark:advancement/recipes/redstone/oddities/crafting/{recipe}.json"),
            )?;
        }
    }
    if let Some(host) = HOST.get() {
        let key = host.saved.register(reg, "pipe_overflow")?;
        OVERFLOW_KEY
            .set(key)
            .map_err(|_| RegistrationError::DuplicateId)?;
        host.breaks.on_player_break(reg, player_break)?;
    }
    if active_ids().is_empty() {
        for kind in ["block", "item"] {
            resources.disable_pack_resource(reg, &format!("quark:tags/{kind}/pipes.json"))?;
        }
    }
    Ok(())
}

struct PipeStates {
    by_state: HashMap<u32, (&'static str, bool)>,
    pipe: [[Option<u32>; 2]; 64],
    encased: [Option<u32>; 64],
}

static PIPE_STATES: OnceLock<PipeStates> = OnceLock::new();

fn pipe_states() -> Option<&'static PipeStates> {
    let content = *CONTENT.get()?;
    Some(PIPE_STATES.get_or_init(|| {
        let mut by_state = HashMap::with_capacity(192);
        let mut pipe = [[None; 2]; 64];
        let mut encased = [None; 64];
        let active = active_ids();
        if active.contains(&PIPE) {
            for mask in 0u8..64 {
                for wet in [false, true] {
                    let sel = format!("{PIPE}[{}]", properties(mask, Some(wet)));
                    if let Some(id) = content.state(&sel) {
                        by_state.insert(id, (PIPE, wet));
                        pipe[usize::from(mask)][usize::from(wet)] = Some(id);
                    }
                }
            }
        }
        if active.contains(&ENCASED) {
            for mask in 0u8..64 {
                let sel = format!("{ENCASED}[{}]", properties(mask, None));
                if let Some(id) = content.state(&sel) {
                    by_state.insert(id, (ENCASED, false));
                    encased[usize::from(mask)] = Some(id);
                }
            }
        }
        PipeStates {
            by_state,
            pipe,
            encased,
        }
    }))
}

fn pipe_state_info(state: u32) -> Option<(&'static str, bool)> {
    pipe_states()?.by_state.get(&state).copied()
}

fn block_id(state: u32) -> Option<&'static str> {
    pipe_state_info(state).map(|(id, _)| id)
}

pub(crate) fn is_pipe(state: u32) -> bool {
    block_id(state).is_some()
}

fn neighbor(pos: Pos, face: Face) -> Pos {
    let [x, y, z] = face.step();
    Pos {
        x: pos.x + x,
        y: pos.y + y,
        z: pos.z + z,
    }
}

fn state_at(world: World<'_>, pos: Pos) -> Option<u32> {
    world.block_state(pos)
}

fn topology(host: &Host, world: World<'_>, pos: Pos) -> [Connection; 6] {
    connections(std::array::from_fn(|i| {
        let face = Face::ALL[i];
        let other = neighbor(pos, face);
        if state_at(world, other).is_some_and(is_pipe) {
            return Connection::Pipe;
        }
        if host
            .containers
            .at(world, other, face.opposite() as u8)
            .is_none()
        {
            return Connection::None;
        }
        let axis = face.step().iter().position(|&step| step != 0).unwrap();
        let offset = world.collision_shape(other).is_some_and(|shape| {
            if face.step()[axis] < 0 {
                shape.iter().all(|b| b.max[axis] < 1.0)
            } else {
                shape.iter().all(|b| b.min[axis] > 0.0)
            }
        });
        if offset {
            Connection::TerminalOffset
        } else {
            Connection::Terminal
        }
    }))
}

fn state_for(id: &str, topology: [Connection; 6], wet: bool) -> Option<u32> {
    let states = pipe_states()?;
    let mask = topology
        .into_iter()
        .enumerate()
        .fold(0u8, |mask, (i, conn)| {
            mask | (u8::from(conn.solid() || (id == ENCASED && conn == Connection::Opening)) << i)
        });
    if id == ENCASED {
        states.encased[usize::from(mask)]
    } else if id == PIPE {
        states.pipe[usize::from(mask)][usize::from(wet)]
    } else {
        None
    }
}

pub(crate) fn place(args: &Placement<'_>) -> Option<u32> {
    let host = HOST.get()?;
    let id = block_id(args.state)?;
    let wet = args
        .world
        .with_fluid_id(args.position, |fluid| fluid == "minecraft:water")
        .unwrap_or(false);
    state_for(id, topology(host, args.world, args.position), wet)
}

/// Use glass directly on a copper pipe, preserving every in-flight stack and
/// the clicked hand in the same cell/player journal decision.
pub(crate) fn use_block(event: &mut UseBlock<'_>) -> BlockUseResult {
    let Some(host) = HOST.get() else {
        return BlockUseResult::Pass;
    };
    if !event.with_item || !is_pipe(event.state) {
        return BlockUseResult::Pass;
    }
    let Some(before) = event.stack.read() else {
        return BlockUseResult::Pass;
    };
    let Ok(mut stack) = fastnbt::from_bytes::<super::Compound>(&before) else {
        return BlockUseResult::Pass;
    };
    let Some(Value::String(held)) = stack.get("id") else {
        return BlockUseResult::Pass;
    };
    if held == "minecraft:stick" {
        // Refresh the connected same-kind network. Ordinary ticks already
        // refresh the topology, so this only repairs stale explicit states.
        let Some(id) = block_id(event.state) else {
            return BlockUseResult::Pass;
        };
        let mut seen = std::collections::HashSet::new();
        let mut queue = vec![event.position];
        let mut fixed = false;
        while let Some(pos) = queue.pop() {
            if !seen.insert(pos) {
                continue;
            }
            let Some((state, wet)) = state_at(event.world, pos).and_then(|state| {
                let (block, wet) = pipe_state_info(state)?;
                (block == id).then_some((state, wet))
            }) else {
                continue;
            };
            if let Some(target) = state_for(id, topology(host, event.world, pos), wet)
                && target != state
            {
                fixed |= event.world.compare_state(pos, state, target);
            }
            queue.extend(Face::ALL.map(|face| neighbor(pos, face)));
        }
        return if fixed {
            BlockUseResult::Success
        } else {
            BlockUseResult::Pass
        };
    }
    if held != "minecraft:glass" || block_id(event.state) != Some(PIPE) || !host.settings.encased {
        return BlockUseResult::Pass;
    }
    let result = (|| -> Option<bool> {
        let player = event.player?;
        let hand = if event.main_hand {
            player.player_selected_slot()?
        } else {
            40
        };
        let snapshot = event.world.entity_snapshot(event.position)?;
        if snapshot.state != event.state || PipeState::read(&snapshot.nbt).is_none() {
            return None;
        }
        let target = state_for(ENCASED, topology(host, event.world, event.position), false)?;
        let after = if event.creative {
            before.clone()
        } else if event.stack.count() == 1 {
            Vec::new()
        } else {
            stack.insert("count".into(), Value::Int((event.stack.count() - 1) as i32));
            fastnbt::to_bytes(&stack).ok()?
        };
        Some(PIPE_REPLACEMENT_HANDLED.with(|handled| {
            let previous = handled.replace(true);
            let committed = host.conversion.replace(
                event.world,
                player,
                &[SlotEdit {
                    slot: hand,
                    expected: &before,
                    replacement: &after,
                }],
                &[block_output::CellEdit {
                    position: event.position,
                    state: snapshot.state,
                    incarnation: snapshot.incarnation,
                    expected: Some(&snapshot.nbt),
                    replacement_state: target,
                    replacement: Some(&snapshot.nbt),
                }],
                None,
            );
            handled.set(previous);
            committed
        }))
    })();
    if result == Some(true) {
        host.effects.play_sound(
            event.world,
            center(event.position),
            "minecraft:block.glass.place",
            abi::SOUND_BLOCKS,
            1.0,
            0.8,
        );
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    }
}

pub(crate) fn comparator(world: World<'_>, pos: Pos, state: u32) -> u8 {
    if !is_pipe(state) {
        return 0;
    }
    world
        .entity_snapshot(pos)
        .and_then(|s| PipeState::read(&s.nbt))
        .map_or(0, |p| p.comparator())
}

fn add_item(pipe: &mut PipeState, bytes: &[u8], face: Face, seed: i64, time: i64) -> bool {
    let Some(item) = fastnbt::from_bytes(bytes)
        .ok()
        .and_then(|stack| Transit::new(stack, face, seed, time))
    else {
        return false;
    };
    pipe.items.push(item);
    true
}

pub(crate) fn receive(offer: Offer<'_>) -> u32 {
    // A real native hopper/dropper must use the journaled transfer callback.
    // Legacy callers may only simulate; a standalone debit is not safe.
    if !offer.simulate
        || !is_pipe(offer.state)
        || offer.world.has_neighbor_signal(offer.position)
        || offer.face >= 6
    {
        return 0;
    }
    u32::from(
        offer
            .world
            .entity_snapshot(offer.position)
            .and_then(|s| PipeState::read(&s.nbt))
            .is_some(),
    )
}

pub(crate) fn transfer_hopper(transfer: HopperTransfer<'_>) -> bool {
    let Some(host) = HOST.get() else {
        return false;
    };
    if transfer.output_slot.is_some() || transfer.world.has_neighbor_signal(transfer.position) {
        return false;
    }
    let Some(face) = Face::from_ordinal(i32::from(transfer.face)) else {
        return false;
    };
    let Some(snapshot) = transfer
        .world
        .entity_snapshot(transfer.position)
        .filter(|s| s.state == transfer.state && is_pipe(s.state))
    else {
        return false;
    };
    let Some(mut pipe) = PipeState::read(&snapshot.nbt) else {
        return false;
    };
    let Some(time) = transfer.world.game_time() else {
        return false;
    };
    let Some(seed) = transfer
        .world
        .random_double()
        .map(|value| (value * 9_007_199_254_740_992.0) as i64)
    else {
        return false;
    };
    if !add_item(&mut pipe, transfer.item, face, seed, time) {
        return false;
    }
    let Some(bytes) = pipe.bytes() else {
        return false;
    };
    let committed = host.mixed.compare_at(
        transfer.world,
        transfer.hopper,
        containers::NO_FACE,
        transfer.hopper_slot,
        transfer.hopper_state,
        transfer.expected,
        transfer.item,
        false,
        &[Participant {
            position: transfer.position,
            expected: &snapshot,
            replacement: &bytes,
        }],
    );
    if committed {
        transfer.world.update_comparator_output(transfer.position);
    }
    committed
}

fn center(pos: Pos) -> [f64; 3] {
    pos.center()
}

fn capture_opening(host: &Host, world: World<'_>, pos: Pos, face: Face, time: i64) {
    let step = face.step();
    let center = center(pos);
    let min = std::array::from_fn(|i| center[i] - 0.25 + 0.5 * f64::from(step[i].min(0)));
    let max = std::array::from_fn(|i| center[i] + 0.25 + 0.5 * f64::from(step[i].max(0)));
    for id in host.ground.query(world, min, max, false) {
        host.entities.with_entity(world, id, |entity| {
            let Some(view) = entity.view() else {
                return;
            };
            // Vanilla Direction.getNearest starts with NORTH and a positive minimum.
            let nearest = Face::ALL
                .into_iter()
                .fold((Face::North, f64::MIN_POSITIVE), |best, side| {
                    let dot = side
                        .step()
                        .into_iter()
                        .zip(view.motion)
                        .map(|(step, motion)| f64::from(step) * motion)
                        .sum::<f64>();
                    if dot > best.1 { (side, dot) } else { best }
                })
                .0;
            if nearest != face.opposite() {
                return;
            }
            let Some(stack) = host.stacks.entity_stack(entity) else {
                return;
            };
            let Some(info) = host.stacks.info(&stack) else {
                return;
            };
            let Some(seed) = world
                .random_double()
                .map(|value| (value * 9_007_199_254_740_992.0) as i64)
            else {
                return;
            };
            let Some(snapshot) = world.entity_snapshot(pos).filter(|s| is_pipe(s.state)) else {
                return;
            };
            let Some(mut pipe) = PipeState::read(&snapshot.nbt) else {
                return;
            };
            if !add_item(&mut pipe, &stack, face, seed, time) {
                return;
            }
            let Some(replacement) = pipe.bytes() else {
                return;
            };
            if host.capture.compare(
                world,
                entity,
                &stack,
                info.count,
                BlockEntityEdit {
                    position: pos,
                    expected: &snapshot,
                    replacement: &replacement,
                },
            ) {
                world.update_comparator_output(pos);
                feedback(host, world, pos, view.position, true, false);
            }
        });
    }
}

fn feedback(host: &Host, world: World<'_>, pos: Pos, at: [f64; 3], pickup: bool, powered: bool) {
    if host.settings.sounds {
        host.effects.play_sound(
            world,
            at,
            if pickup {
                "quark:block.pipe.pickup"
            } else {
                "quark:block.pipe.shoot"
            },
            abi::SOUND_BLOCKS,
            1.0,
            if powered { 0.025 } else { 1.0 },
        );
    }
    if host.settings.vibrations {
        world.emit_game_event(
            if pickup {
                "minecraft:projectile_land"
            } else {
                "minecraft:projectile_shoot"
            },
            center(pos),
            None,
        );
    }
}

fn fits(host: &Host, world: World<'_>, pos: Pos, face: Face) -> bool {
    let other = neighbor(pos, face);
    if state_at(world, other).is_some_and(is_pipe) {
        return !world.has_neighbor_signal(other);
    }
    // Zeta's canPutIntoInv(..., doSimulation=false) checks handler presence,
    // not capacity. A full destination is still a route; passOut bounces it.
    host.containers
        .at(world, other, face.opposite() as u8)
        .is_some()
}

fn update(world: World<'_>, pos: Pos, snapshot: &EntitySnapshot, pipe: &PipeState) -> bool {
    pipe.bytes()
        .is_some_and(|bytes| world.compare_entity(pos, snapshot, &bytes))
}

fn settle_item(host: &Host, world: World<'_>, pos: Pos, index: usize, time: i64) -> Option<()> {
    let snapshot = world.entity_snapshot(pos)?;
    let mut pipe = PipeState::read(&snapshot.nbt)?;
    let mut item = pipe.items.get(index)?.clone();
    let bytes = fastnbt::to_bytes(&item.stack).ok()?;
    let progress = item.advance(time, host.settings.speed, |face| {
        fits(host, world, pos, face)
    });
    match progress {
        Progress::Waiting => {
            if item != pipe.items[index] {
                pipe.items[index] = item;
                update(world, pos, &snapshot, &pipe);
            }
        }
        Progress::Eject(face) => {
            pipe.items.remove(index);
            let replacement = pipe.bytes()?;
            let powered = world.has_neighbor_signal(pos);
            let step = face.step();
            let shift = if block_id(snapshot.state) == Some(ENCASED) {
                0.7
            } else {
                0.4
            };
            let mut at = center(pos);
            at[1] -= 0.25;
            for i in 0..3 {
                at[i] -= f64::from(step[i]) * (shift + if i == 1 { 0.15 } else { 0.0 });
            }
            let velocity = step.map(|v| -f64::from(v) * if powered { 0.125 } else { 0.5 });
            if host.output.item(
                world,
                BlockEntityEdit {
                    position: pos,
                    expected: &snapshot,
                    replacement: &replacement,
                },
                &bytes,
                at,
                velocity,
            ) {
                world.update_comparator_output(pos);
                feedback(host, world, pos, at, false, powered);
            }
        }
        Progress::Transfer(face) => {
            let other = neighbor(pos, face);
            let other_state = state_at(world, other)?;
            pipe.items.remove(index);
            let replacement = pipe.bytes()?;
            if is_pipe(other_state) {
                let target = world.entity_snapshot(other)?;
                let mut receiving = PipeState::read(&target.nbt)?;
                receiving.items.push(item.hop(time));
                let target_bytes = receiving.bytes()?;
                if host.multi.compare(
                    world,
                    &[
                        Participant {
                            position: pos,
                            expected: &snapshot,
                            replacement: &replacement,
                        },
                        Participant {
                            position: other,
                            expected: &target,
                            replacement: &target_bytes,
                        },
                    ],
                ) {
                    world.update_comparator_output(pos);
                    world.update_comparator_output(other);
                }
                return Some(());
            }
            if let Some(container) = host.containers.at(world, other, face.opposite() as u8) {
                if let Some(target) = world.entity_snapshot(other)
                    && let Some((accepted, target_bytes)) =
                        super::accepted_prefix(&item.stack, |offered| {
                            host.plans.insert(&container, &target, offered)
                        })
                {
                    let mut after = pipe.clone();
                    if let Some(remaining) = super::stack_remainder(&item.stack, accepted)? {
                        after.items.insert(index, item.bounce(remaining, time)?);
                    }
                    let after = after.bytes()?;
                    if host.multi.compare(
                        world,
                        &[
                            Participant {
                                position: pos,
                                expected: &snapshot,
                                replacement: &after,
                            },
                            Participant {
                                position: other,
                                expected: &target,
                                replacement: &target_bytes,
                            },
                        ],
                    ) {
                        world.update_comparator_output(pos);
                        world.update_comparator_output(other);
                    }
                    return Some(());
                }
                {
                    let total = host.stacks.info(&bytes)?.count;
                    for slot in 0..container.slots()? {
                        let Some(remainder) = container.insert(slot, &bytes, true) else {
                            continue;
                        };
                        let left = if remainder.is_empty() {
                            0
                        } else {
                            host.stacks.info(&remainder)?.count
                        };
                        if left >= total {
                            continue;
                        }
                        let mut moved = item.stack.clone();
                        moved.insert("count".into(), Value::Int((total - left) as i32));
                        let moved = fastnbt::to_bytes(&moved).ok()?;
                        // Retain a ready-to-transfer remainder until the other slots
                        // have been attempted. Each individual credit is journaled.
                        let mut after = pipe.clone();
                        if left != 0 {
                            let mut remaining = item.clone();
                            remaining.stack = fastnbt::from_bytes(&remainder).ok()?;
                            after.items.insert(index, remaining);
                        }
                        let after = after.bytes()?;
                        if host.mixed.compare(
                            &container,
                            slot,
                            other_state,
                            &container.stack(slot).unwrap_or_default(),
                            &moved,
                            true,
                            &[Participant {
                                position: pos,
                                expected: &snapshot,
                                replacement: &after,
                            }],
                        ) {
                            world.update_comparator_output(pos);
                        }
                        return Some(());
                    }
                }
            }
            pipe.items
                .insert(index, item.bounce(item.stack.clone(), time)?);
            update(world, pos, &snapshot, &pipe);
        }
    }
    Some(())
}

fn break_pipe(
    host: &Host,
    world: World<'_>,
    pos: Pos,
    snapshot: &EntitySnapshot,
    pipe: &PipeState,
    drop_block: bool,
    overload: bool,
) -> bool {
    let Some((id, wet)) = pipe_state_info(snapshot.state) else {
        return false;
    };
    let mut stacks: Vec<Vec<u8>> = match pipe
        .items
        .iter()
        .map(|item| fastnbt::to_bytes(&item.stack))
        .collect::<Result<_, _>>()
    {
        Ok(stacks) => stacks,
        Err(_) => return false,
    };
    if drop_block {
        let Ok(stack) = fastnbt::to_bytes(&fastnbt::nbt!({"id": id, "count": 1i32})) else {
            return false;
        };
        stacks.insert(0, stack);
    }
    let Some(content) = CONTENT.get() else {
        return false;
    };
    let Some(replacement_state) = content.state(if wet {
        "minecraft:water[level=0]"
    } else {
        "minecraft:air"
    }) else {
        return false;
    };
    let Some(dimension) = world.dimension_id() else {
        return false;
    };
    let committed_count = stacks.len().min(abi::MAX_BLOCK_BREAK_DROPS);
    let drops = stacks[..committed_count]
        .iter()
        .map(Vec::as_slice)
        .collect::<Vec<_>>();
    let overflow = &stacks[committed_count..];
    let cell = block_output::CellEdit {
        position: pos,
        state: snapshot.state,
        incarnation: snapshot.incarnation,
        expected: Some(&snapshot.nbt),
        replacement_state,
        replacement: None,
    };
    let committed = PIPE_REPLACEMENT_HANDLED.with(|handled| {
        let previous = handled.replace(true);
        let committed = if overflow.is_empty() {
            host.breaks.break_drops(world, cell, &drops)
        } else {
            store_overflow(host, world, cell, &drops, dimension, overflow).is_some()
        };
        handled.set(previous);
        committed
    });
    if committed && overload {
        host.effects.particles_with_options(
            world,
            "minecraft:block",
            center(pos),
            [0.5; 3],
            0.15,
            64,
            ParticleOption::Block(snapshot.state),
            None,
        );
    }
    committed
}

fn read_overflow(
    host: &Host,
    world: World<'_>,
    key: saved_data::Key,
) -> Option<(Option<Vec<u8>>, OverflowArchive)> {
    let expected = host.saved.read(&world, key);
    let archive = match expected.as_deref() {
        Some(bytes) => fastnbt::from_bytes(bytes).ok()?,
        None => OverflowArchive::new(),
    };
    Some((expected, archive))
}

fn store_overflow(
    host: &Host,
    world: World<'_>,
    cell: block_output::CellEdit<'_>,
    drops: &[&[u8]],
    dimension: &str,
    overflow: &[Vec<u8>],
) -> Option<()> {
    let key = *OVERFLOW_KEY.get()?;
    let (expected, mut archive) = read_overflow(host, world, key)?;
    let pos = cell.position;
    archive
        .entry(dimension.to_owned())
        .or_default()
        .push(HashMap::from([
            (
                "position".into(),
                Value::IntArray(IntArray::new(vec![pos.x, pos.y, pos.z])),
            ),
            (
                "items".into(),
                Value::List(
                    overflow
                        .iter()
                        .map(|stack| {
                            Value::ByteArray(ByteArray::new(
                                stack.iter().map(|&byte| byte as i8).collect(),
                            ))
                        })
                        .collect(),
                ),
            ),
        ]));
    let replacement = fastnbt::to_bytes(&archive).ok()?;
    let stored = host.breaks.break_drops_archive(
        world,
        cell,
        drops,
        ArchiveEdit {
            key,
            expected: expected.as_deref(),
            replacement: &replacement,
        },
    );
    if stored {
        OVERFLOW_EMPTY_WORLD.store(usize::MAX, std::sync::atomic::Ordering::Relaxed);
    }
    stored.then_some(())
}

fn publish_overflow(host: &Host, world: World<'_>, dimension: &str) -> Option<()> {
    let key = *OVERFLOW_KEY.get()?;
    let (expected, mut archive) = read_overflow(host, world, key)?;
    if archive.is_empty() {
        OVERFLOW_EMPTY_WORLD.store(world.id(), std::sync::atomic::Ordering::Relaxed);
        return None;
    }
    let batches = archive.get_mut(dimension)?;
    let (index, pos) = batches.iter().enumerate().find_map(|(index, batch)| {
        let Value::IntArray(position) = batch.get("position")? else {
            return None;
        };
        let &[x, y, z] = &position[..] else {
            return None;
        };
        let pos = Pos { x, y, z };
        state_at(world, pos).map(|_| (index, pos))
    })?;
    let batch = &mut batches[index];
    let Value::List(items) = batch.get_mut("items")? else {
        return None;
    };
    let count = items.len().min(abi::MAX_BLOCK_BREAK_DROPS);
    let stacks: Vec<_> = items
        .drain(..count)
        .map(|value| match value {
            Value::ByteArray(stack) => Some(
                stack
                    .into_inner()
                    .into_iter()
                    .map(|byte| byte as u8)
                    .collect::<Vec<_>>(),
            ),
            _ => None,
        })
        .collect::<Option<_>>()?;
    if items.is_empty() {
        batches.remove(index);
    }
    if batches.is_empty() {
        archive.remove(dimension);
    }
    let replacement = fastnbt::to_bytes(&archive).ok()?;
    let drops: Vec<_> = stacks.iter().map(Vec::as_slice).collect();
    host.archive_drops
        .spawn(
            world,
            center(pos),
            &drops,
            ArchiveEdit {
                key,
                expected: expected.as_deref(),
                replacement: &replacement,
            },
            None,
        )
        .then_some(())
}

fn player_break(event: block_output::PlayerBreak<'_>) -> block_output::BreakDecision {
    use block_output::BreakDecision;
    if !is_pipe(event.state) {
        return BreakDecision::Pass;
    }
    if !event.allowed {
        return BreakDecision::Denied;
    }
    let Some(host) = HOST.get() else {
        return BreakDecision::Denied;
    };
    let Some(snapshot) = event
        .world
        .entity_snapshot(event.position)
        .filter(|s| s.state == event.state)
    else {
        return BreakDecision::Denied;
    };
    let Some(pipe) = PipeState::read(&snapshot.nbt) else {
        return BreakDecision::Denied;
    };
    if break_pipe(
        host,
        event.world,
        event.position,
        &snapshot,
        &pipe,
        event.drop_block,
        false,
    ) {
        BreakDecision::Committed
    } else {
        BreakDecision::Denied
    }
}

/// Quark's BasePipeBlock drops every in-flight stack when the block is
/// replaced. The old block entity is still readable in this callback.
pub(crate) fn replaced(world: World<'_>, event: &ContentEvent) {
    // Explicit break, overload and encasing transactions already move the
    // exact contents. Do not queue a second copy for those replacements.
    if PIPE_REPLACEMENT_HANDLED.with(Cell::get) {
        return;
    }
    if !is_pipe(event.previous) || matches!(event.reason, abi::MOVED_STATE_CHANGED | abi::UNLOADED)
    {
        return;
    }
    let Some((dimension, bytes)) = world.dimension_id().zip(world.block_entity(event.position))
    else {
        return;
    };
    let Some(pipe) = PipeState::read(&bytes) else {
        return;
    };
    let Ok(stacks) = pipe
        .items
        .into_iter()
        .map(|item| fastnbt::to_bytes(&item.stack))
        .collect::<Result<Vec<_>, _>>()
    else {
        return;
    };
    if !stacks.is_empty() {
        PENDING_DROPS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push((dimension, event.position, stacks));
        HAS_PENDING_DROPS.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

fn publish_replaced_drops(host: &Host, world: World<'_>, dimension: &'static str) {
    if !HAS_PENDING_DROPS.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let pending = {
        let mut queued = PENDING_DROPS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut pending = Vec::new();
        let mut retained = Vec::with_capacity(queued.len());
        for entry in queued.drain(..) {
            if entry.0 == dimension {
                pending.push(entry);
            } else {
                retained.push(entry);
            }
        }
        *queued = retained;
        HAS_PENDING_DROPS.store(!queued.is_empty(), std::sync::atomic::Ordering::Relaxed);
        pending
    };
    for (_, pos, stacks) in pending {
        let mut position = center(pos);
        position[1] -= 0.25;
        let mut retry = Vec::new();
        for stack in stacks {
            if host
                .stacks
                .spawn(world, position, [0.0, 0.1, 0.0], &stack)
                .is_none()
            {
                retry.push(stack);
            }
        }
        if !retry.is_empty() {
            PENDING_DROPS
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push((dimension, pos, retry));
            HAS_PENDING_DROPS.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

fn render(host: &Host, world: World<'_>, pos: Pos, pipe: &PipeState, visual: &mut Visual) {
    let mut index = 0;
    if host.settings.render {
        for item in &pipe.items {
            let Ok(bytes) = fastnbt::to_bytes(&item.stack) else {
                continue;
            };
            let Some(info) = host.stacks.info(&bytes) else {
                continue;
            };
            let fraction = (f64::from(item.ticks) / f64::from(host.settings.speed)).clamp(0.0, 1.0);
            let direction = if fraction < 0.5 {
                item.incoming.opposite()
            } else {
                item.outgoing
            };
            let step = direction.step();
            let mut at = center(pos);
            for axis in 0..3 {
                at[axis] += f64::from(step[axis]) * (fraction - 0.5);
            }
            let Some(Value::String(name)) = item.stack.get("id") else {
                continue;
            };
            let potato = name == "quark:tiny_potato";
            if potato {
                at[1] += 0.225;
            }
            let angle = (item.age as f32 * 2.0).to_radians();
            let scale = if potato { 0.5 } else { 0.4 };
            let copies = match info.count {
                0..=1 => 1,
                2..=16 => 2,
                17..=32 => 3,
                33..=48 => 4,
                _ => 5,
            };
            let mut rng = JavaRandom::new(i64::from(host.stacks.registry_id(name).unwrap_or(187)));
            for copy in 0..copies {
                let mut position = at;
                if copy != 0 {
                    let [x, y, z] = std::array::from_fn::<_, 3, _>(|_| {
                        (rng.next_float() * 2.0 - 1.0) * 0.15 * scale
                    });
                    let (sin, cos) = (angle * 2.0).sin_cos();
                    position[0] += f64::from(x * cos + z * sin);
                    position[1] += f64::from(y);
                    position[2] += f64::from(-x * sin + z * cos);
                }
                let display = ItemDisplay {
                    position,
                    rotation: [0.0, angle.sin(), 0.0, angle.cos()],
                    scale,
                    context: 8,
                    interpolation: 1,
                };
                if let Some((id, old)) = visual.items.get_mut(index) {
                    if (old == &bytes || host.displays.set_item(world, *id, &bytes))
                        && host.displays.update(world, *id, &display)
                    {
                        if old != &bytes {
                            *old = bytes.clone();
                        }
                    } else {
                        host.displays.remove(world, *id);
                        *id = host
                            .displays
                            .spawn_item(world, &bytes, &display)
                            .unwrap_or(0);
                        *old = bytes.clone();
                    }
                } else {
                    visual.items.push((
                        host.displays
                            .spawn_item(world, &bytes, &display)
                            .unwrap_or(0),
                        bytes.clone(),
                    ));
                }
                index += 1;
            }
        }
    }
    while visual.items.len() > index {
        if let Some((id, _)) = visual.items.pop() {
            host.displays.remove(world, id);
        }
    }
}

fn flare_pose(pos: Pos, face: Face, conn: Connection, encased: bool) -> Option<ItemDisplay> {
    let shift = match conn {
        Connection::Opening => {
            if encased {
                0.1875
            } else {
                -0.125
            }
        }
        Connection::Terminal => 0.125,
        Connection::TerminalOffset => 0.1875,
        _ => return None,
    };
    let h = std::f32::consts::FRAC_1_SQRT_2;
    let rotation = match face {
        Face::South => IDENTITY,
        Face::North => [0.0, 1.0, 0.0, 0.0],
        Face::West => [0.0, -h, 0.0, h],
        Face::East => [0.0, h, 0.0, h],
        Face::Down => [h, 0.0, 0.0, h],
        Face::Up => [0.0, h, h, 0.0],
    };
    let step = face.step();
    let mut position = center(pos);
    for axis in 0..3 {
        position[axis] += f64::from(step[axis]) * (0.5 + shift);
    }
    Some(ItemDisplay {
        position,
        rotation,
        scale: 1.0,
        context: 0,
        interpolation: 0,
    })
}

fn render_flares(
    host: &Host,
    world: World<'_>,
    pos: Pos,
    topology: [Connection; 6],
    encased: bool,
    visual: &mut Visual,
) {
    static STACK: OnceLock<Vec<u8>> = OnceLock::new();
    let stack = STACK.get_or_init(|| {
        fastnbt::to_bytes(&fastnbt::nbt!({
            "id": "minecraft:paper", "count": 1i32,
            "components": {"minecraft:item_model": "quark:moddedmc/parts/pipe_flare"}
        }))
        .expect("fixed valid pipe flare stack")
    });
    for face in Face::ALL {
        let conn = topology[face as usize];
        let slot = &mut visual.flares[face as usize];
        let Some(pose) = flare_pose(pos, face, conn, encased) else {
            if let Some((id, _, _)) = slot.take() {
                host.displays.remove(world, id);
            }
            continue;
        };
        if let Some((id, old, old_encased)) = *slot {
            if old == conn && old_encased == encased {
                continue;
            }
            host.displays.remove(world, id);
        }
        *slot = host
            .displays
            .spawn_item(world, stack, &pose)
            .map(|id| (id, conn, encased));
    }
}

fn clear_visual(host: &Host, world: World<'_>, visual: &mut Visual) {
    for (id, _) in visual.items.drain(..) {
        host.displays.remove(world, id);
    }
    for slot in &mut visual.flares {
        if let Some((id, _, _)) = slot.take() {
            host.displays.remove(world, id);
        }
    }
}

fn tick_one(host: &Host, world: World<'_>, pos: Pos, time: i64, visual: &mut Visual) -> Option<()> {
    let state = state_at(world, pos)?;
    let (id, wet) = pipe_state_info(state)?;
    let topology = topology(host, world, pos);
    if let Some(next) = state_for(id, topology, wet)
        && next != state
    {
        world.compare_state(pos, state, next);
    }
    if !world.has_neighbor_signal(pos) {
        for face in Face::ALL {
            if topology[face as usize] == Connection::Opening {
                capture_opening(host, world, pos, face, time);
            }
        }
    } else if time.rem_euclid(10) == 0 {
        host.effects.particles_with_options(
            world,
            "minecraft:dust",
            center(pos),
            [0.2; 3],
            0.0,
            3,
            ParticleOption::Dust {
                rgb: [255, 0, 0],
                scale: 1.0,
            },
            None,
        );
    }
    let snapshot = world.entity_snapshot(pos)?;
    let pipe = PipeState::read(&snapshot.nbt)?;
    let mut mutated = false;
    if pipe.overloaded(host.settings.max_items) {
        break_pipe(host, world, pos, &snapshot, &pipe, true, true);
        mutated = true;
    } else if !pipe.items.is_empty() {
        for index in (0..pipe.items.len()).rev() {
            settle_item(host, world, pos, index, time);
        }
        mutated = true;
    }
    let rendered = if mutated {
        world
            .entity_snapshot(pos)
            .and_then(|s| PipeState::read(&s.nbt))
    } else {
        Some(pipe)
    };
    if let Some(pipe) = rendered {
        render(host, world, pos, &pipe, visual);
        render_flares(host, world, pos, topology, id == ENCASED, visual);
    }
    Some(())
}

pub(crate) fn tick(world: World<'_>, events: &[ContentEvent]) {
    let overflow_pending =
        OVERFLOW_EMPTY_WORLD.load(std::sync::atomic::Ordering::Relaxed) != world.id();
    if events.is_empty()
        && !HAS_LOADED.load(std::sync::atomic::Ordering::Relaxed)
        && !HAS_PENDING_DROPS.load(std::sync::atomic::Ordering::Relaxed)
        && !overflow_pending
    {
        return;
    }
    let Some((host, dimension)) = HOST.get().zip(world.dimension_id()) else {
        return;
    };
    if overflow_pending {
        let _ = publish_overflow(host, world, dimension);
    }
    publish_replaced_drops(host, world, dimension);
    if events.is_empty() && !HAS_LOADED.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let Some(time) = world.game_time() else {
        return;
    };
    let mut loaded = LOADED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    for event in events {
        let key = (dimension, event.position);
        if event.reason == abi::UNLOADED || !is_pipe(event.state) {
            if let Some(mut visual) = loaded.remove(&key) {
                clear_visual(host, world, &mut visual);
            }
        } else {
            loaded.entry(key).or_default();
        }
    }
    loaded.retain(|&(dim, pos), visual| {
        if dim != dimension {
            return true;
        }
        if tick_one(host, world, pos, time, visual).is_some() {
            return true;
        }
        clear_visual(host, world, visual);
        false
    });
    HAS_LOADED.store(!loaded.is_empty(), std::sync::atomic::Ordering::Relaxed);
}
