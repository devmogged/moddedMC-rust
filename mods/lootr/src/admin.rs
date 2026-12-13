//! Owner-bound operator views of already claimed inventories.
use super::*;
use moddedmc_api::{
    Command, Pos,
    abi::{BlockUpdate, UPDATE_ALL},
    inventory_menu::{Action, Managed, ManagedChange, ManagedSlots},
};

const CREATE_BASE: u64 = 100;
const FORCE_CHUNK: u64 = 12;
const FORCE_RADIUS: u64 = 13;
const FORCE_ALL: u64 = 14;
const CREATE_CART: u64 = 15;
const CREATE_CART_EXPLICIT: u64 = 16;
const CUSTOM_CHEST: u64 = 17;
const CUSTOM_AREA: u64 = 18;
const CUSTOM_MAP: u64 = 19;
const CREATE_FRAME: u64 = 20;
const CREATE_FRAME_EXPLICIT: u64 = 21;
const AREA_COORDS: [&str; 6] = ["x1", "y1", "z1", "x2", "y2", "z2"];

pub(super) fn add_conversion_nodes(nodes: &mut Vec<Node<'static>>) {
    for (name, tag) in [("force_chunk", FORCE_CHUNK), ("force_all", FORCE_ALL)] {
        nodes.push(Node {
            parent: None,
            name,
            argument: Argument::Literal,
            tag: Some(tag),
        });
    }
    let parent = nodes.len() as u32;
    nodes.push(Node {
        parent: None,
        name: "force_radius",
        argument: Argument::Literal,
        tag: None,
    });
    nodes.push(Node {
        parent: Some(parent),
        name: "radius",
        argument: Argument::Integer {
            min: 1,
            max: i32::MAX,
        },
        tag: Some(FORCE_RADIUS),
    });
    for (name, tag, count) in [
        ("custom-chest", CUSTOM_CHEST, 3),
        ("custom-area-old", CUSTOM_AREA, 6),
    ] {
        let mut parent = nodes.len() as u32;
        nodes.push(Node {
            parent: None,
            name,
            argument: Argument::Literal,
            tag: None,
        });
        for (index, name) in AREA_COORDS[..count].iter().enumerate() {
            let next = nodes.len() as u32;
            nodes.push(Node {
                parent: Some(parent),
                name,
                argument: Argument::Integer {
                    min: i32::MIN,
                    max: i32::MAX,
                },
                tag: (index + 1 == count).then_some(tag),
            });
            parent = next;
        }
    }
    let parent = nodes.len() as u32;
    nodes.push(Node {
        parent: None,
        name: "custom-map",
        argument: Argument::Literal,
        tag: None,
    });
    nodes.push(Node {
        parent: Some(parent),
        name: "dimension",
        argument: Argument::Identifier,
        tag: Some(CUSTOM_MAP),
    });
}

pub(super) fn is_conversion_tag(tag: u64) -> bool {
    (FORCE_CHUNK..=FORCE_ALL).contains(&tag) || (CUSTOM_CHEST..=CUSTOM_MAP).contains(&tag)
}

fn source_block(point: [f64; 3]) -> Option<Pos> {
    point
        .iter()
        .all(|&n| n.is_finite() && n >= f64::from(i32::MIN) && n < f64::from(i32::MAX))
        .then_some(Pos {
            x: point[0].floor() as i32,
            y: point[1].floor() as i32,
            z: point[2].floor() as i32,
        })
}

pub(super) fn force_conversion(tag: u64, command: &Command<'_>) -> i32 {
    let (Some(runtime), Ok(commands)) = (RUNTIME.get().copied(), commands::require()) else {
        return 0;
    };
    if (CUSTOM_CHEST..=CUSTOM_MAP).contains(&tag) {
        return custom_conversion(runtime, commands, tag, command);
    }
    let Some(world) = runtime.api.content.command_world(command) else {
        return 0;
    };
    let Some(pos) = commands
        .origin(command)
        .and_then(|(point, _)| source_block(point))
    else {
        return 0;
    };
    let radius = match tag {
        FORCE_CHUNK => Some(0),
        FORCE_RADIUS => {
            let Some(radius) = commands.integer(command, "radius") else {
                return 0;
            };
            Some(radius)
        }
        _ => None,
    };
    let Some(count) = runtime.api.conversion.queue_loaded(world, pos, radius) else {
        commands.failure(
            command,
            "Could not schedule loaded chunks for Lootr conversion.",
        );
        return 0;
    };
    if count == 0 {
        commands.failure(command, "No loaded ticking chunks in that area.");
        return 0;
    }
    command.reply(&format!(
        "Queued {count} loaded chunks for Lootr conversion."
    ));
    1
}

fn custom_conversion(
    runtime: Runtime,
    commands: commands::Commands,
    tag: u64,
    command: &Command<'_>,
) -> i32 {
    let conversion = runtime.api.conversion;
    let queued = if tag == CUSTOM_MAP {
        commands
            .string(command, "dimension")
            .and_then(|dimension| {
                let dimension = table_id(&dimension)?;
                content::loaded_worlds::require()
                    .ok()?
                    .with_world(&dimension, |world| {
                        conversion.queue_populated(world, "lootr", None, reference_conversion)
                    })
            })
            .unwrap_or(false)
    } else {
        let Some(world) = runtime.api.content.command_world(command) else {
            return 0;
        };
        let coord = |i: usize| commands.integer(command, AREA_COORDS[i]);
        let (Some(x), Some(y), Some(z)) = (coord(0), coord(1), coord(2)) else {
            return 0;
        };
        let first = Pos { x, y, z };
        if tag == CUSTOM_CHEST {
            return match conversion.convert_populated(
                world,
                "lootr",
                Some([first; 2]),
                reference_conversion,
            ) {
                Some(1) => {
                    command.reply("Converted 1 populated Lootr containers.");
                    1
                }
                _ => {
                    commands.failure(
                        command,
                        "No eligible populated containers could be converted.",
                    );
                    0
                }
            };
        }
        let (Some(x2), Some(y2), Some(z2)) = (coord(3), coord(4), coord(5)) else {
            return 0;
        };
        conversion.queue_populated(
            world,
            "lootr",
            Some([
                Pos {
                    x: x.min(x2),
                    y: y.min(y2),
                    z: z.min(z2),
                },
                Pos {
                    x: x.max(x2),
                    y: y.max(y2),
                    z: z.max(z2),
                },
            ]),
            reference_conversion,
        )
    };
    if queued {
        command.reply("Queued populated Lootr container conversion.");
        1
    } else {
        commands.failure(
            command,
            "Could not queue populated Lootr container conversion.",
        );
        0
    }
}

fn reference_conversion(candidate: Candidate<'_>) -> Decision {
    let Some(api) = API.get() else {
        return Decision::Pass;
    };
    let Some(state) = variants::converted(api.content, api.tags, candidate.state) else {
        return Decision::Pass;
    };
    let Some(nbt) = reference_data(candidate.nbt, &format!("{:032x}", rand::random::<u128>()))
    else {
        return Decision::Pass;
    };
    Decision::Convert { state, nbt }
}

fn reference_data(source: &[u8], id: &str) -> Option<Vec<u8>> {
    use fastnbt::Value;
    let mut data: HashMap<String, Value> = fastnbt::from_bytes(source).ok()?;
    let Value::List(items) = data.remove("Items")? else {
        return None;
    };
    if items.is_empty() || data.contains_key("LootTable") || data.contains_key("LootrId") {
        return None;
    }
    data.insert("LootrId".into(), Value::String(id.into()));
    data.insert("LootrIsCustomInventory".into(), Value::Byte(1));
    data.insert("LootrCustomInventory".into(), Value::List(items));
    let nbt = fastnbt::to_bytes(&data).ok()?;
    let chest: ChestData = fastnbt::from_bytes(&nbt).ok()?;
    chest.reference_slots()?;
    Some(nbt)
}

pub(super) fn add_creation_nodes(nodes: &mut Vec<Node<'static>>) {
    let mut add = |name, tag, explicit| {
        let parent = nodes.len() as u32;
        nodes.push(Node {
            parent: None,
            name,
            argument: Argument::Literal,
            tag: Some(tag),
        });
        nodes.push(Node {
            parent: Some(parent),
            name: "table",
            argument: Argument::Identifier,
            tag: Some(explicit),
        });
    };
    add("cart", CREATE_CART, CREATE_CART_EXPLICIT);
    add("item_frame", CREATE_FRAME, CREATE_FRAME_EXPLICIT);
    for (index, variant) in variants::VARIANTS.iter().enumerate() {
        let tag = CREATE_BASE + index as u64 * 2;
        let name = variant.id.trim_start_matches("lootr:");
        add(name, tag, tag + 1);
        // Preserve existing scripts using block IDs alongside the release command names.
        match name {
            "decorated_pot" => add("pot", tag, tag + 1),
            "suspicious_sand" => add("sand", tag, tag + 1),
            "suspicious_gravel" => add("gravel", tag, tag + 1),
            _ => {}
        }
    }
}

pub(super) fn is_creation_tag(tag: u64) -> bool {
    matches!(
        tag,
        CREATE_CART | CREATE_CART_EXPLICIT | CREATE_FRAME | CREATE_FRAME_EXPLICIT
    ) || (CREATE_BASE..CREATE_BASE + 2 * variants::VARIANTS.len() as u64).contains(&tag)
}

fn table_id(value: &str) -> Option<String> {
    let (namespace, path) = value.split_once(':').unwrap_or(("minecraft", value));
    let valid =
        |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-' | b'.');
    if namespace.is_empty()
        || path.is_empty()
        || namespace.len() + path.len() >= 256
        || !namespace.bytes().all(valid)
        || !path.bytes().all(|b| valid(b) || b == b'/')
    {
        return None;
    }
    Some(format!("{namespace}:{path}"))
}

fn creation_table(
    runtime: Runtime,
    world: World<'_>,
    commands: commands::Commands,
    command: &Command<'_>,
    explicit: bool,
) -> Option<String> {
    use rand::seq::IteratorRandom;
    let tables = runtime.api.loot.table_ids(world)?;
    if explicit {
        let table = table_id(&commands.string(command, "table")?)?;
        return tables.contains(&table).then_some(table);
    }
    tables
        .into_iter()
        .filter(|id| {
            id.split_once(':').is_some_and(|(_, path)| {
                ["archaeology/", "chests/", "gameplay/fishing", "pots/"]
                    .iter()
                    .any(|prefix| path.starts_with(prefix))
            })
        })
        .choose(&mut rand::rng())
}

fn frame_item(stacks: ItemStacks, requested: Option<String>) -> Option<Vec<u8>> {
    use fastnbt::Value;

    // ItemFrameCommandType interprets the argument as an item key, even when
    // it names no loot table. Missing items select from the live registry.
    let id = requested
        .filter(|id| id != "minecraft:air" && stacks.registry_id(id).is_some())
        .unwrap_or_else(|| {
            // Rejection sampling keeps sparse modded IDs equally likely without
            // enumerating the registry on the server thread.
            (0..=u16::MAX)
                .filter_map(|_| stacks.registry_name(u32::from(rand::random::<u16>())))
                .find(|id| id != "minecraft:air")
                .unwrap_or_else(|| "minecraft:chest".into())
        });
    fastnbt::to_bytes(&HashMap::from([
        ("id", Value::String(id)),
        ("count", Value::Int(1)),
        ("components", Value::Compound(HashMap::new())),
    ]))
    .ok()
}

pub(super) fn create(tag: u64, command: &Command<'_>) -> i32 {
    let (Some(runtime), Ok(commands)) = (RUNTIME.get().copied(), commands::require()) else {
        return 0;
    };
    let Some(world) = runtime.api.content.command_world(command) else {
        return 0;
    };
    let Some((point, [yaw, pitch])) = commands.origin(command) else {
        return 0;
    };
    // CommandLootr casts each source coordinate to int before constructing BlockPos.
    let Some(pos) = source_block(point.map(f64::trunc)) else {
        return 0;
    };
    if matches!(tag, CREATE_FRAME | CREATE_FRAME_EXPLICIT) {
        let requested = if tag == CREATE_FRAME_EXPLICIT {
            let Some(id) = commands
                .string(command, "table")
                .and_then(|id| table_id(&id))
            else {
                commands.failure(command, "Invalid item identifier.");
                return 0;
            };
            Some(id)
        } else {
            creation_table(runtime, world, commands, command, false)
        };
        const UP: u8 = 1;
        return if let Some(stack) = frame_item(runtime.api.stacks, requested)
            && runtime
                .api
                .private_frames
                .spawn(world, pos, UP, "lootr", &stack)
        {
            command.reply("Created Lootr item frame.");
            1
        } else {
            commands.failure(
                command,
                "Could not create a Lootr item frame at the command source.",
            );
            0
        };
    }
    let explicit = if tag < CREATE_BASE {
        tag == CREATE_CART_EXPLICIT
    } else {
        !(tag - CREATE_BASE).is_multiple_of(2)
    };
    let Some(table) = creation_table(runtime, world, commands, command, explicit) else {
        commands.failure(
            command,
            if explicit {
                "Unknown loot table."
            } else {
                "No eligible loot tables."
            },
        );
        return 0;
    };
    if matches!(tag, CREATE_CART | CREATE_CART_EXPLICIT) {
        return if runtime.api.private_containers.spawn_cart(
            world,
            pos,
            yaw,
            "lootr",
            &table,
            rand::random(),
        ) {
            command.reply(&format!("Created Lootr minecart with loot table {table}."));
            1
        } else {
            commands.failure(
                command,
                "Could not create a Lootr minecart at the command source.",
            );
            0
        };
    }
    let index = ((tag - CREATE_BASE) / 2) as usize;
    let Some(variant) = variants::VARIANTS.get(index).copied() else {
        return 0;
    };
    let Some(state) = variants::creation_state(runtime.api.content, variant, yaw, pitch) else {
        return 0;
    };
    let Some(air) = runtime.api.content.state("minecraft:air") else {
        return 0;
    };
    // Only replace air, never an existing inventory or other player's block.
    if !world.compare_transition(
        BlockUpdate {
            position: pos,
            state,
            flags: UPDATE_ALL,
        },
        air,
        None,
    ) {
        commands.failure(
            command,
            "Creation requires a loaded air block at the command source.",
        );
        return 0;
    }
    let Some(snapshot) = world.entity_snapshot(pos) else {
        commands.failure(
            command,
            "Block placed but its entity is unavailable; no loot table assigned.",
        );
        return 0;
    };
    if snapshot.state != state {
        return 0;
    }
    let Ok(mut fields) =
        fastnbt::from_bytes::<std::collections::HashMap<String, fastnbt::Value>>(&snapshot.nbt)
    else {
        return 0;
    };
    let Ok(chest) = fastnbt::from_bytes::<ChestData>(&snapshot.nbt) else {
        return 0;
    };
    if !chest.id.is_empty() || chest.protected() || chest.locked() {
        return 0;
    }
    fields.insert("LootTable".into(), fastnbt::Value::String(table.clone()));
    fields.insert(
        "LootTableSeed".into(),
        fastnbt::Value::Long(rand::random::<i64>()),
    );
    fields.insert(
        "LootrId".into(),
        fastnbt::Value::String(format!("{:032x}", rand::random::<u128>())),
    );
    if fastnbt::to_bytes(&fields).is_ok_and(|bytes| world.compare_entity(pos, &snapshot, &bytes)) {
        command.reply(&format!("Created {} with loot table {table}.", variant.id));
        1
    } else {
        // A failed or stale metadata edit must never delete a changed entity.
        commands.failure(command, "Block placed but loot table assignment failed.");
        0
    }
}

#[derive(serde::Deserialize, serde::Serialize)]
struct Context {
    view: ViewContext,
    viewer: String,
    owner: String,
}

pub(super) fn uuid(text: &str) -> Option<[u8; 16]> {
    let compact = if text.len() == 36 {
        if ![8, 13, 18, 23].iter().all(|&i| text.as_bytes()[i] == b'-') {
            return None;
        }
        text.replace('-', "")
    } else {
        text.into()
    };
    if compact.len() != 32 || !compact.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(u128::from_str_radix(&compact, 16).ok()?.to_be_bytes())
}

fn display_uuid(id: &str) -> String {
    format!(
        "{}-{}-{}-{}-{}",
        &id[..8],
        &id[8..12],
        &id[12..16],
        &id[16..20],
        &id[20..]
    )
}

pub(super) fn register(
    menus: Managed,
    registry: &mut Registry<'_>,
) -> Result<MenuKind, RegistrationError> {
    menus.register(
        registry,
        changed,
        |_: Action<'_>| {},
        valid,
        |_, slot, _| usize::from(slot) < SIZE,
        |_, _| ((1u64 << SIZE) - 1) | moddedmc_api::abi::MENU_ROUTE_PLAYER_FALLBACK,
    )
}

fn valid(view: Validity<'_>) -> bool {
    let (Some(runtime), Ok(context)) =
        (RUNTIME.get(), fastnbt::from_bytes::<Context>(view.context))
    else {
        return false;
    };
    view.player
        .with_entity_context(|_, entity| runtime.api.mobs.uuid(entity))
        .flatten()
        .map(owner_hex)
        .as_deref()
        == Some(context.viewer.as_str())
        && valid_context(view.player, view.world, &context.view)
}

fn changed(event: ManagedChange<'_>) {
    let (Some(runtime), Some(policy), Ok(context)) = (
        RUNTIME.get().copied(),
        POLICY.get(),
        fastnbt::from_bytes::<Context>(event.context),
    ) else {
        return;
    };
    if owner_hex(event.change.player_uuid) != context.viewer {
        return;
    }
    let Some(owner) = uuid(&context.owner) else {
        return;
    };
    changed_owner(runtime, policy, event.change, owner, Some(&context.view));
}

fn snapshot(
    runtime: Runtime,
    world: World<'_>,
    pos: Pos,
) -> Option<(ChestData, EntitySnapshot, state::Site)> {
    let snapshot = world.entity_snapshot(pos)?;
    variants::kind(runtime.api.content, snapshot.state)?;
    let data: ChestData = fastnbt::from_bytes(&snapshot.nbt).ok()?;
    let site = state::Site {
        dimension: world.dimension_id()?.into(),
        position: position(pos),
    };
    Some((data, snapshot, site))
}

pub(super) fn command(tag: u64, command: &Command<'_>) -> i32 {
    let (Some(runtime), Ok(commands)) = (RUNTIME.get().copied(), commands::require()) else {
        return 0;
    };
    if tag == 7 {
        let (Some(x), Some(y), Some(z)) = (
            commands.integer(command, "x"),
            commands.integer(command, "y"),
            commands.integer(command, "z"),
        ) else {
            return 0;
        };
        let Some(world) = runtime.api.content.command_world(command) else {
            return 0;
        };
        let Some((chest, _, site)) = snapshot(runtime, world, Pos { x, y, z }) else {
            command.reply("No Lootr block entity exists at that location.");
            return 0;
        };
        let Ok(_guard) = LOCK.lock() else { return 0 };
        let owners = if chest.id.is_empty() {
            Vec::new()
        } else {
            let Some(index) = shards::shard_for(&chest.id) else {
                return 0;
            };
            let mut store = ShardStore { runtime, world };
            let Some(shard) = shards::load_or_init(&mut store, index) else {
                return 0;
            };
            if !shard.archive.site_available(&chest.id, &site) {
                return 0;
            }
            shard
                .archive
                .opener_ids(&chest.id)
                .map(display_uuid)
                .collect::<Vec<_>>()
        };
        command.reply(&format!(
            "BlockEntity at location {x}, {y}, {z} has {} openers. UUIDs as follows:",
            owners.len()
        ));
        for owner in owners {
            let name = uuid(&owner).and_then(|id| commands.cached_player_name(command, id));
            if let Some(name) = name {
                command.reply(&format!("UUID: {owner}, user profile: {name}"));
            } else {
                command.reply(&format!("UUID: {owner}"));
            }
        }
        return 1;
    }
    if tag == 8 || tag == 10 {
        command.reply(if tag == 8 {
            "Must provide player name."
        } else {
            "Must provide player UUID."
        });
        return 1;
    }
    let owner = if tag == 11 {
        let Some(text) = commands.string(command, "uuid") else {
            return 0;
        };
        let Some(owner) = uuid(&text) else {
            commands.failure(command, "Invalid UUID.");
            return 0;
        };
        owner
    } else {
        let Some(name) = commands.string(command, "player") else {
            return 0;
        };
        let mut owner = None;
        commands.online_player(command, &name, |_, entity, _| {
            owner = runtime.api.mobs.uuid(entity);
        });
        let Some(owner) = owner.or_else(|| commands.cached_player_uuid(command, &name)) else {
            commands.failure(command, "Player profile not found in the server cache.");
            return 0;
        };
        owner
    };
    let Some(player) = command.player else {
        commands.failure(command, "Command can only be executed by a player.");
        return 0;
    };
    let Some(world) = runtime.api.content.command_world(command) else {
        return 0;
    };
    if open(runtime, player, world, owner) {
        1
    } else {
        commands.failure(
            command,
            "No usable stored inventory for that owner in the container you are standing on.",
        );
        0
    }
}

fn open(runtime: Runtime, player: Player<'_>, world: World<'_>, owner: [u8; 16]) -> bool {
    let point = player.position();
    if ![point.x, point.y, point.z]
        .iter()
        .all(|n| n.is_finite() && *n >= f64::from(i32::MIN) && *n < f64::from(i32::MAX))
    {
        return false;
    }
    let mut pos = Pos {
        x: point.x.floor() as i32,
        y: point.y.floor() as i32,
        z: point.z.floor() as i32,
    };
    let found = snapshot(runtime, world, pos).or_else(|| {
        pos.y = pos.y.checked_sub(1)?;
        snapshot(runtime, world, pos)
    });
    let Some((chest, snapshot, site)) = found else {
        return false;
    };
    let (Some(policy), Some(index), Some(viewer)) = (
        POLICY.get(),
        shards::shard_for(&chest.id),
        player
            .with_entity_context(|_, entity| runtime.api.mobs.uuid(entity))
            .flatten(),
    ) else {
        return false;
    };
    let (id, inventory, context, title) = {
        let Ok(_guard) = LOCK.lock() else {
            return false;
        };
        let Some(now) = clock(world) else {
            return false;
        };
        let Some(shard) = archive(runtime, world, index) else {
            return false;
        };
        let Some(record) = shard.archive.owner_record(&chest.id, owner) else {
            return false;
        };
        if record.site.as_ref() != Some(&site)
            || !site_matches(world, record)
            || shard.archive.claim_due(&chest.id, policy, now)
            || site_decaying(&site.dimension, site.position)
        {
            return false;
        }
        let Some(kind) = variants::kind(runtime.api.content, snapshot.state) else {
            return false;
        };
        if kind.pot() {
            return false;
        }
        let Some(inventory) = shards::menu_id(index, record.id) else {
            return false;
        };
        let expires_at = shard
            .archive
            .schedule(&chest.id)
            .and_then(|s| s.active_menu_deadline(policy));
        let Some(Some(epoch)) = with_queue(&site.dimension, |q| q.epoch(site.position)) else {
            return false;
        };
        let Ok(context) = fastnbt::to_bytes(&Context {
            viewer: owner_hex(viewer),
            owner: owner_hex(owner),
            view: ViewContext {
                site,
                container: chest.id.clone(),
                incarnation: snapshot.incarnation as i64,
                epoch,
                expires_at,
                team_owner: None,
            },
        }) else {
            return false;
        };
        (record.id, inventory, context, chest.title(kind))
    };
    runtime.api.admin_menus.open(
        &player,
        runtime.admin_menu,
        inventory,
        &title,
        ManagedSlots {
            world,
            access: &[Access {
                take: true,
                insert: true,
            }; SIZE],
            controls: &[],
            context: &context,
        },
        || {
            let _guard = LOCK.lock().ok()?;
            let shard = archive(runtime, world, index)?;
            let record = shard.archive.get(id, owner)?;
            site_matches(world, record).then(|| record.slots())
        },
    )
}
