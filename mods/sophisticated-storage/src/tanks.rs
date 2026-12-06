use std::{
    collections::HashMap,
    ffi::c_void,
    sync::{LazyLock, Mutex},
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    block_displays::{self, BlockDisplay},
    content::{
        self, Block, BlockMaterial, Content, ContentEvent, EntitySnapshot, Placement, ShapeBox,
        State, World,
    },
    effects,
    fluid_world::{self, FluidRegistration},
    interaction::{BlockUseResult, UseBlock},
    multi_entity_cas::{self, Participant},
    player_transactions::{self, BlockEntityEdit, SlotEdit},
    services::{self, fluid_handlers},
};

use crate::{
    API, View,
    blocks::{HORIZONTAL, horizontal_facing},
    controller, filter_menu, filters,
    inventory::{Compound, decode_stack},
    magnets, packing, stack_upgrades, storage_io, voiding,
};

const BUCKET: u32 = 1_000;
const EMPTY_BUCKET: &str = "minecraft:bucket";
const FLUID: &str = "tankFluid";
const VOIDED: &str = "voidedFluid";
const XP: &str = "sophisticatedcore:xp_still";
pub(crate) const MB_PER_POINT: u32 = 20;
const SHAPE: &[ShapeBox] = &[
    ShapeBox {
        min: [1, 0, 1],
        max: [15, 16, 15],
    },
    ShapeBox {
        min: [0, 0, 0],
        max: [16, 2, 16],
    },
    ShapeBox {
        min: [0, 14, 0],
        max: [16, 16, 16],
    },
];

struct Tier {
    id: &'static str,
    name: &'static str,
    model: &'static str,
    capacity: u32,
    upgrade_slots: u8,
}

const TIERS: &[Tier] = &[
    Tier {
        id: "sophisticatedstorage:tank",
        name: "Tank",
        model: "sophisticatedstorage:block/tank",
        capacity: 8_000,
        upgrade_slots: 1,
    },
    Tier {
        id: "sophisticatedstorage:copper_tank",
        name: "Copper Tank",
        model: "sophisticatedstorage:block/copper_tank",
        capacity: 12_000,
        upgrade_slots: 1,
    },
    Tier {
        id: "sophisticatedstorage:iron_tank",
        name: "Iron Tank",
        model: "sophisticatedstorage:block/iron_tank",
        capacity: 16_000,
        upgrade_slots: 2,
    },
    Tier {
        id: "sophisticatedstorage:gold_tank",
        name: "Gold Tank",
        model: "sophisticatedstorage:block/gold_tank",
        capacity: 32_000,
        upgrade_slots: 3,
    },
    Tier {
        id: "sophisticatedstorage:diamond_tank",
        name: "Diamond Tank",
        model: "sophisticatedstorage:block/diamond_tank",
        capacity: 64_000,
        upgrade_slots: 4,
    },
    Tier {
        id: "sophisticatedstorage:netherite_tank",
        name: "Netherite Tank",
        model: "sophisticatedstorage:block/netherite_tank",
        capacity: 128_000,
        upgrade_slots: 5,
    },
];

static HANDLERS: fluid_handlers::Table = fluid_handlers::Table {
    size: size_of::<fluid_handlers::Table>(),
    query,
    transfer,
};
static PLAN: fluid_handlers::PlanTable = fluid_handlers::PlanTable {
    size: size_of::<fluid_handlers::PlanTable>(),
    plan,
};

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    services::require_host()?;
    fluid_world::require_registration()?;
    fluid_world::require_registry()?;
    player_transactions::require()?.require_block_drop()?;
    effects::require()?.require_game_events()
}

pub(crate) fn register(content: Content, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    for tier in TIERS {
        let selectors = HORIZONTAL.map(|(face, _)| format!("facing={face}"));
        let states = std::array::from_fn::<_, 4, _>(|index| State {
            properties: &selectors[index],
            physical: "minecraft:glass",
            model: tier.model,
            rotating_model: "",
            x: 0,
            y: HORIZONTAL[index].1,
            orientation: [0.0, 0.0, 0.0, 1.0],
            shape: SHAPE,
        });
        content.add_block(
            reg,
            &Block {
                id: tier.id,
                display_name: tier.name,
                entity: tier.id,
                item_model: tier.model,
                states: &states,
            },
            Some(crate::blocks::place),
        )?;
        content.set_block_material(
            reg,
            tier.id,
            &BlockMaterial {
                template: "minecraft:stone",
                hardness: Some(2.5),
                map_color: Some("metal"),
            },
        )?;
    }
    let host = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: both immutable static tables implement the advertised version and ABI.
    unsafe {
        host.publish(
            reg,
            "sophisticated-storage:fluid_handlers",
            fluid_handlers::VERSION,
            (&raw const HANDLERS).cast(),
        )?;
        host.publish(
            reg,
            "sophisticated-storage:fluid_transfer_plan",
            fluid_handlers::PLAN_VERSION,
            (&raw const PLAN).cast(),
        )
    }
}

pub(crate) fn ids() -> impl Iterator<Item = &'static str> {
    TIERS.iter().map(|tier| tier.id)
}

pub(crate) fn is_id(id: &str) -> bool {
    tier(id).is_some()
}

pub(crate) fn is_state(state: u32) -> bool {
    tier_at(state).is_some()
}

pub(crate) fn placement(event: &Placement<'_>) -> Option<u32> {
    let tier = tier_at(event.state)?;
    if !event.yaw.is_finite() {
        return None;
    }
    let (face, _) = HORIZONTAL[horizontal_facing(event.yaw)];
    API.get()?
        .content
        .state(&format!("{}[facing={face}]", tier.id))
}

fn tier(id: &str) -> Option<&'static Tier> {
    TIERS.iter().find(|tier| tier.id == id)
}

fn tier_at(state: u32) -> Option<&'static Tier> {
    let selector = API.get()?.content.describe_state(state)?;
    tier(selector.split_once('[')?.0)
}

struct Tank {
    data: Compound,
    fluid: String,
    amount: u32,
    tier: &'static Tier,
}

impl Tank {
    fn read(bytes: &[u8]) -> Option<Self> {
        let data: Compound = fastnbt::from_bytes(bytes).ok()?;
        let Some(Value::String(id)) = data.get("id") else {
            return None;
        };
        let tier = tier(id)?;
        let (fluid, amount) = match data.get(FLUID) {
            None => (String::new(), 0),
            Some(Value::Compound(stack)) => match (stack.get("id"), stack.get("amount")) {
                (Some(Value::String(id)), Some(Value::Int(amount)))
                    if valid_fluid(id)
                        && *amount > 0
                        && amount.cast_unsigned() <= tier.capacity =>
                {
                    (id.clone(), amount.cast_unsigned())
                }
                _ => return None,
            },
            _ => return None,
        };
        Some(Self {
            data,
            fluid,
            amount,
            tier,
        })
    }

    fn exchange(&mut self, fluid: &str, request: u32, insert: bool) -> u32 {
        if request == 0 || self.amount != 0 && self.fluid != fluid {
            return 0;
        }
        if insert && self.amount == 0 && crate::locking::is_locked(&self.data) {
            return 0;
        }
        if insert {
            if voids(&self.data, fluid, "always") {
                self.record_void(request);
                return request;
            }
            self.fluid = fluid.to_owned();
            let amount = request.min(self.tier.capacity - self.amount);
            self.amount += amount;
            if amount < request
                && (voids(&self.data, fluid, "storage_overflow")
                    || voids(&self.data, fluid, "slot_overflow"))
            {
                self.record_void(request - amount);
                request
            } else {
                amount
            }
        } else {
            let amount = request.min(self.amount);
            self.amount -= amount;
            amount
        }
    }

    fn record_void(&mut self, amount: u32) {
        // A fully voided fill still needs a block-entity edit in the hand transaction.
        let previous = match self.data.get(VOIDED) {
            Some(Value::Long(value)) => *value,
            _ => 0,
        };
        self.data.insert(
            VOIDED.into(),
            Value::Long(previous.wrapping_add(i64::from(amount))),
        );
    }

    fn encode(mut self) -> Option<Vec<u8>> {
        if self.amount == 0 {
            self.data.remove(FLUID);
        } else {
            self.data.insert(
                FLUID.into(),
                Value::Compound(Compound::from([
                    ("id".into(), Value::String(self.fluid)),
                    ("amount".into(), Value::Int(self.amount as i32)),
                ])),
            );
        }
        fastnbt::to_bytes(&self.data).ok()
    }
}

fn voids(data: &Compound, fluid: &str, mode: &str) -> bool {
    stack_upgrades::installed(data).iter().any(|entry| {
        let Value::Compound(upgrade) = entry else {
            return false;
        };
        let Some(id) = filters::item_id(upgrade).filter(|id| voiding::label(id).is_some()) else {
            return false;
        };
        let Some(slots) = filters::slot_count(id) else {
            return false;
        };
        let Some(settings) = filters::settings(upgrade) else {
            return false;
        };
        if settings.get("enabled") == Some(&Value::Byte(0))
            || filters::string(settings, voiding::MODE, "always") != mode
        {
            return false;
        }
        let matched = filters::compound(settings, "filter_fluids").is_some_and(|samples| {
            (0..slots).any(|slot| {
                samples
                    .get(&slot.to_string())
                    .is_some_and(|entry| matches!(entry, Value::String(id) if id == fluid))
            })
        }) || filters::compound(settings, "filter_items").is_some_and(|samples| {
            (0..slots).any(|slot| {
                let sample = filters::compound(samples, &slot.to_string());
                sample.and_then(filters::item_id).is_some_and(|item| {
                    fluid_world::require_registration()
                        .ok()
                        .and_then(|registry| bucket_fluid(registry, item))
                        .as_deref()
                        == Some(fluid)
                })
            })
        });
        matched == (settings.get("is_allow_list") != Some(&Value::Byte(0)))
    })
}

pub(crate) fn upgrade_view(world: World<'_>, pos: Pos) -> Option<(View, EntitySnapshot, Compound)> {
    let (saved, tank) = snapshot(world, pos)?;
    Some((
        View {
            position: pos,
            incarnation: saved.incarnation,
            partner: 0,
            page: u8::MAX,
            reject_shulkers: false,
            base_limit: 0,
            upgrade_start: 0,
            upgrade_slots: tank.tier.upgrade_slots,
        },
        saved,
        tank.data,
    ))
}

pub(crate) fn magnet_radius(world: World<'_>, pos: Pos) -> Option<f64> {
    let (_, tank) = snapshot(world, pos)?;
    magnets::xp_radius(&tank.data)
}

pub(crate) fn xp_insertion(
    world: World<'_>,
    pos: Pos,
    points: u64,
) -> Option<(EntitySnapshot, Vec<u8>, u64)> {
    let (saved, mut tank) = snapshot(world, pos)?;
    let request =
        u32::try_from(points.min(u64::from(u32::MAX / MB_PER_POINT))).ok()? * MB_PER_POINT;
    let accepted = tank.exchange(XP, request, true);
    let points = accepted.div_ceil(MB_PER_POINT);
    (points != 0).then_some((saved, tank.encode()?, u64::from(points)))
}

pub(crate) fn plan_pump(
    world: World<'_>,
    pos: Pos,
    request: u32,
    insert: bool,
    granularity: u32,
) -> Option<(EntitySnapshot, Vec<u8>, u32)> {
    let (saved, mut tank) = snapshot(world, pos)?;
    let fluid = if tank.amount == 0 || tank.fluid == XP {
        XP.to_owned()
    } else if moddedmc_api::tags::require()
        .ok()?
        .contains("fluid", "c:experience", &tank.fluid)
    {
        tank.fluid.clone()
    } else {
        return None;
    };
    let available = if insert {
        if ["always", "storage_overflow", "slot_overflow"]
            .into_iter()
            .any(|mode| voids(&tank.data, &fluid, mode))
        {
            request
        } else {
            tank.tier.capacity - tank.amount
        }
    } else {
        tank.amount
    };
    let mut amount = request.min(available);
    amount -= amount % granularity;
    if amount == 0 || tank.exchange(&fluid, amount, insert) != amount {
        return None;
    }
    Some((saved, tank.encode()?, amount))
}

pub(crate) fn refresh_contents(world: World<'_>, pos: Pos) {
    world.update_comparator_output(pos);
    refresh(world, pos);
}

fn valid_fluid(id: &str) -> bool {
    id.len() <= 1024
        && id != "minecraft:empty"
        && id.split_once(':').is_some_and(|(namespace, path)| {
            !namespace.is_empty()
                && !path.is_empty()
                && namespace
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"_-.".contains(&c))
                && path
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"_-./".contains(&c))
        })
}

fn snapshot(world: World<'_>, pos: Pos) -> Option<(EntitySnapshot, Tank)> {
    let saved = world.entity_snapshot(pos)?;
    let tank = read_snapshot(&saved)?;
    Some((saved, tank))
}

fn read_snapshot(saved: &EntitySnapshot) -> Option<Tank> {
    let actual = tier_at(saved.state)?;
    let tank = Tank::read(&saved.nbt)?;
    if actual.id != tank.tier.id || packing::is_packed_bytes(&saved.nbt) {
        return None;
    }
    Some(tank)
}

fn targets(world: World<'_>, pos: Pos, saved: EntitySnapshot) -> Vec<(Pos, EntitySnapshot, Tank)> {
    if let Some(tank) = read_snapshot(&saved) {
        return vec![(pos, saved, tank)];
    }
    let Some((root, root_saved)) = storage_io::root(world, pos, saved.state) else {
        return Vec::new();
    };
    controller::network(world, root, &root_saved.nbt)
        .into_iter()
        .filter_map(|pos| {
            let (saved, tank) = snapshot(world, pos)?;
            Some((pos, saved, tank))
        })
        .collect()
}

pub(crate) fn comparator(world: World<'_>, pos: Pos, state: u32) -> u8 {
    snapshot(world, pos)
        .filter(|(saved, _)| saved.state == state)
        .map_or(0, |(_, tank)| {
            if tank.amount == 0 {
                0
            } else {
                (1 + 14 * tank.amount / tank.tier.capacity) as u8
            }
        })
}

fn bucket_fluid(registry: FluidRegistration, bucket: &str) -> Option<String> {
    match bucket {
        "minecraft:water_bucket" => Some("minecraft:water".into()),
        "minecraft:lava_bucket" => Some("minecraft:lava".into()),
        _ => registry.by_bucket(bucket).map(|pair| pair.source),
    }
}

fn filled_bucket(registry: FluidRegistration, fluid: &str) -> Option<String> {
    match fluid {
        "minecraft:water" => Some("minecraft:water_bucket".into()),
        "minecraft:lava" => Some("minecraft:lava_bucket".into()),
        _ => registry.by_fluid(fluid).map(|pair| pair.bucket),
    }
}

fn stack(id: &str) -> Option<Vec<u8>> {
    fastnbt::to_bytes(&Compound::from([
        ("id".into(), Value::String(id.into())),
        ("count".into(), Value::Int(1)),
    ]))
    .ok()
}

pub(crate) fn use_block(event: &UseBlock<'_>) -> Option<BlockUseResult> {
    tier_at(event.state)?;
    if !event.with_item {
        let player = event.player?.as_player()?;
        return filter_menu::open_from_tank(event.world, &player, event.position)
            .then_some(BlockUseResult::Consume);
    }
    let Some(before) = event.stack.read() else {
        return Some(BlockUseResult::TryEmptyHand);
    };
    let held = decode_stack(&before)?;
    let Value::String(id) = held.get("id")? else {
        return None;
    };
    let (old, mut tank) = snapshot(event.world, event.position)?;
    if old.state != event.state {
        return Some(BlockUseResult::Fail);
    }
    if let Some(state) = upgraded_state(id, tank.tier, old.state) {
        return Some(upgrade_tier(event, &before, &held, &old, tank, state));
    }
    if voiding::label(id).is_some() || magnets::label(id).is_some() || id == crate::xp_pump::ID {
        let mut upgrades =
            stack_upgrades::read_slots(&tank.data, usize::from(tank.tier.upgrade_slots))?;
        let Some(slot) = upgrades.iter_mut().find(|slot| slot.is_none()) else {
            return Some(BlockUseResult::Fail);
        };
        let Value::Int(count) = held.get("count")? else {
            return None;
        };
        if *count < 1 {
            return Some(BlockUseResult::Fail);
        }
        let next = if event.creative {
            before.clone()
        } else {
            crate::limited::remainder(&before, count - 1)?
        };
        let mut upgrade = held;
        upgrade.insert("count".into(), Value::Int(1));
        *slot = Some(upgrade);
        stack_upgrades::write_slots(&mut tank.data, upgrades);
        let data = tank.encode()?;
        let applied = if event.creative {
            event.world.compare_entity(event.position, &old, &data)
        } else {
            event.compare_hand_block(&before, &next, &old, &data)
        };
        if applied {
            magnets::changed(event.world, event.position);
            crate::xp_pump::changed(event.world, event.position);
            return Some(BlockUseResult::Success);
        }
        return Some(BlockUseResult::Fail);
    }
    let registry = fluid_world::require_registration().ok()?;
    let insert = id != EMPTY_BUCKET;
    let (fluid, next) = if insert {
        let Some(fluid) = bucket_fluid(registry, id) else {
            return Some(BlockUseResult::TryEmptyHand);
        };
        (fluid, stack(EMPTY_BUCKET)?)
    } else {
        (
            tank.fluid.clone(),
            stack(&filled_bucket(registry, &tank.fluid)?)?,
        )
    };
    if tank.exchange(&fluid, BUCKET, insert) != BUCKET {
        return Some(BlockUseResult::Fail);
    }
    let data = tank.encode()?;
    let success = if event.creative {
        exchange_creative(event, &next, &old, &data).unwrap_or(false)
    } else {
        match held.get("count") {
            Some(Value::Int(1)) => event.compare_hand_block(&before, &next, &old, &data),
            Some(Value::Int(count)) if *count > 1 => {
                exchange_stacked_hand(event, &before, &next, &old, &data, *count - 1)
                    .unwrap_or(false)
            }
            _ => false,
        }
    };
    if success {
        event.world.update_comparator_output(event.position);
        refresh(event.world, event.position);
        bucket_effects(event, &fluid, insert);
        Some(BlockUseResult::Success)
    } else {
        Some(BlockUseResult::Fail)
    }
}

fn upgraded_state(item: &str, current: &Tier, state: u32) -> Option<u32> {
    let (source, target) = crate::tiers::upgrade_path(item)?;
    let name = current.id.strip_prefix("sophisticatedstorage:")?;
    if source != name.strip_suffix("_tank").unwrap_or("basic") {
        return None;
    }
    let target = tier(&format!("sophisticatedstorage:{target}_tank"))?;
    if target.capacity <= current.capacity {
        return None;
    }
    let content = API.get()?.content;
    let description = content.describe_state(state)?;
    let properties = description.strip_prefix(current.id)?;
    content.state(&format!("{}{properties}", target.id))
}

fn upgrade_tier(
    event: &UseBlock<'_>,
    before: &[u8],
    held: &Compound,
    old: &EntitySnapshot,
    mut tank: Tank,
    state: u32,
) -> BlockUseResult {
    let upgrade = || {
        let Value::Int(count) = held.get("count")? else {
            return None;
        };
        if *count < 1 {
            return None;
        }
        let tier = tier_at(state)?;
        tank.data.insert("id".into(), Value::String(tier.id.into()));
        let data = tank.encode()?;
        Some(if event.creative {
            event
                .world
                .compare_replace_entity(event.position, old, state, Some(&data))
        } else {
            let next = crate::limited::remainder(before, count - 1)?;
            event.compare_hand_block_state(before, &next, old, state, &data)
        })
    };
    if upgrade() == Some(true) {
        event.world.update_comparator_output(event.position);
        refresh(event.world, event.position);
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    }
}

fn bucket_effects(event: &UseBlock<'_>, fluid: &str, insert: bool) {
    let Ok(effects) = effects::require() else {
        return;
    };
    let pos = event.position;
    let center = [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y) + 0.5,
        f64::from(pos.z) + 0.5,
    ];
    let sound = match (fluid, insert) {
        ("minecraft:water", true) => Some("minecraft:item.bucket.empty"),
        ("minecraft:water", false) => Some("minecraft:item.bucket.fill"),
        ("minecraft:lava", true) => Some("minecraft:item.bucket.empty_lava"),
        ("minecraft:lava", false) => Some("minecraft:item.bucket.fill_lava"),
        _ => None,
    };
    if let Some(sound) = sound {
        effects.play_sound(event.world, center, sound, abi::SOUND_BLOCKS, 1.0, 1.0);
    }
    let game_event = if insert {
        "minecraft:fluid_place"
    } else {
        "minecraft:fluid_pickup"
    };
    effects.emit_game_event(
        event.world,
        game_event,
        center,
        event.player.map(|player| player.id()),
    );
}

fn exchange_stacked_hand(
    event: &UseBlock<'_>,
    before: &[u8],
    next: &[u8],
    old: &EntitySnapshot,
    data: &[u8],
    remaining: i32,
) -> Option<bool> {
    let player = event.player?;
    let hand = if event.main_hand {
        player.player_selected_slot()?
    } else {
        40
    };
    let held = crate::limited::remainder(before, remaining)?;
    let hand_edit = SlotEdit {
        slot: hand,
        expected: before,
        replacement: &held,
    };
    let block = BlockEntityEdit {
        position: event.position,
        expected: old,
        replacement: data,
    };
    let transactions = player_transactions::require().ok()?;
    let item = decode_stack(next)?;
    let max_count = API.get()?.stacks.info(next)?.max_count;
    let match_in = |slot| {
        if slot == hand {
            return None;
        }
        let before = player.player_inventory_stack(slot)?;
        let existing = decode_stack(&before)?;
        let count = matching_bucket(&item, existing)?;
        if count.cast_unsigned() >= max_count {
            return None;
        }
        let after = crate::limited::remainder(&before, count + 1)?;
        Some((slot, before, after))
    };
    let output = [player.player_selected_slot()?, 40]
        .into_iter()
        .chain(0..36)
        .find_map(match_in)
        .or_else(|| {
            (0..36)
                .filter(|&slot| slot != hand)
                .find(|&slot| player.player_inventory_stack(slot).is_none())
                .map(|slot| (slot, Vec::new(), next.to_vec()))
        });
    Some(if let Some((slot, expected, replacement)) = output {
        transactions.compare(
            event.world,
            player,
            &[
                hand_edit,
                SlotEdit {
                    slot,
                    expected: &expected,
                    replacement: &replacement,
                },
            ],
            Some(block),
        )
    } else {
        transactions.compare_block_drop(event.world, player, hand_edit, block, next)
    })
}

fn matching_bucket(item: &Compound, mut existing: Compound) -> Option<i32> {
    let Some(Value::Int(count)) = existing.insert("count".into(), Value::Int(1)) else {
        return None;
    };
    (count > 0 && *item == existing).then_some(count)
}

fn exchange_creative(
    event: &UseBlock<'_>,
    next: &[u8],
    old: &EntitySnapshot,
    data: &[u8],
) -> Option<bool> {
    let player = event.player?;
    let item = decode_stack(next)?;
    let mut empty = None;
    for slot in 0..36 {
        match player.player_inventory_stack(slot) {
            Some(bytes) => {
                let existing = decode_stack(&bytes)?;
                if matching_bucket(&item, existing).is_some() {
                    return Some(event.world.compare_entity(event.position, old, data));
                }
            }
            None => {
                empty.get_or_insert(slot);
            }
        }
    }
    Some(if let Some(slot) = empty {
        player_transactions::require().ok()?.compare(
            event.world,
            player,
            &[SlotEdit {
                slot,
                expected: &[],
                replacement: next,
            }],
            Some(BlockEntityEdit {
                position: event.position,
                expected: old,
                replacement: data,
            }),
        )
    } else {
        event.world.compare_entity(event.position, old, data)
    })
}

unsafe extern "C" fn query(
    raw: abi::WorldRef,
    pos: Pos,
    face: u8,
    context: *mut c_void,
    visit: fluid_handlers::TankVisit,
) -> bool {
    std::panic::catch_unwind(|| {
        if face >= 6 {
            return false;
        }
        // SAFETY: the world and visitor are borrowed for this synchronous query.
        unsafe {
            services::with_borrowed_world(raw, |world| {
                let Some(saved) = world.entity_snapshot(pos) else {
                    return false;
                };
                let tanks = targets(world, pos, saved);
                for (_, _, tank) in &tanks {
                    visit(
                        context,
                        abi::Str::from(tank.fluid.as_str()),
                        tank.amount,
                        tank.tier.capacity,
                    );
                }
                !tanks.is_empty()
            })
        }
        .unwrap_or(false)
    })
    .unwrap_or(false)
}

unsafe extern "C" fn transfer(
    raw: abi::WorldRef,
    pos: Pos,
    face: u8,
    fluid: abi::Str,
    amount: u32,
    insert: bool,
    simulate: bool,
) -> u32 {
    std::panic::catch_unwind(|| {
        if face >= 6 || fluid.len == 0 || fluid.len > 1024 {
            return 0;
        }
        // SAFETY: the provider borrows the ID for the duration of this transfer.
        let fluid = unsafe { fluid.str() };
        if !valid_fluid(fluid)
            || fluid_world::require_registry()
                .ok()
                .and_then(|registry| registry.registry_id(fluid))
                .is_none()
        {
            return 0;
        }
        // SAFETY: the provider borrows the live world for this synchronous call.
        unsafe {
            services::with_borrowed_world(raw, |world| {
                transfer_to_targets(world, pos, fluid, amount, insert, simulate).unwrap_or(0)
            })
        }
        .unwrap_or(0)
    })
    .unwrap_or(0)
}

fn transfer_to_targets(
    world: World<'_>,
    pos: Pos,
    fluid: &str,
    amount: u32,
    insert: bool,
    simulate: bool,
) -> Option<u32> {
    let saved = world.entity_snapshot(pos)?;
    let port = storage_io::kind(saved.state);
    if insert && port == Some(storage_io::OUTPUT) || !insert && port == Some(storage_io::INPUT) {
        return None;
    }
    let mut tanks = targets(world, pos, saved);
    if insert {
        // Fill matching tanks before empty tanks while preserving the network order.
        tanks.sort_by_key(|(_, _, tank)| tank.amount == 0);
    }
    let mut moved = 0;
    let mut changes = Vec::new();
    for (pos, before, mut tank) in tanks {
        let accepted = tank.exchange(fluid, amount - moved, insert);
        if accepted == 0 {
            continue;
        }
        changes.push((pos, before, tank.encode()?));
        moved += accepted;
        if moved == amount || changes.len() == abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS {
            break;
        }
    }
    if moved == 0 || simulate {
        return Some(moved);
    }
    let committed = if let [(pos, expected, next)] = changes.as_slice() {
        world.compare_entity(*pos, expected, next)
    } else {
        let edits = changes
            .iter()
            .map(|(pos, expected, next)| Participant {
                position: *pos,
                expected,
                replacement: next,
            })
            .collect::<Vec<_>>();
        multi_entity_cas::require().ok()?.compare(world, &edits)
    };
    if !committed {
        return None;
    }
    for (pos, _, _) in changes {
        world.update_comparator_output(pos);
        refresh(world, pos);
    }
    Some(moved)
}

unsafe extern "C" fn plan(
    _: u32,
    face: u8,
    entity: abi::Str,
    fluid: abi::Str,
    components: abi::Str,
    amount: u32,
    insert: bool,
    out: abi::Sink,
) -> bool {
    std::panic::catch_unwind(|| {
        if face >= 6 || amount == 0 || components.len != 0 || fluid.len == 0 || fluid.len > 1024 {
            return false;
        }
        // SAFETY: the preimage, ID and sink are borrowed for this pure call.
        unsafe {
            let (entity, id) = (entity.bytes(), fluid.str());
            if packing::is_packed_bytes(entity) || !valid_fluid(id) {
                return false;
            }
            let Some(mut tank) = Tank::read(entity) else {
                return false;
            };
            if tank.exchange(id, amount, insert) != amount {
                return false;
            }
            let Some(next) = tank.encode() else {
                return false;
            };
            (out.put)(out.ctx, 0, abi::Str::new(&next));
            true
        }
    })
    .unwrap_or(false)
}

pub(crate) fn portable(state: u32, item: &[u8], saved: &[u8]) -> Option<Vec<u8>> {
    let tank = Tank::read(saved)?;
    if (tank.amount == 0 && !stack_upgrades::has_installed(&tank.data))
        || tier_at(state)?.id != tank.tier.id
    {
        return None;
    }
    API.get()?.stacks.portable_block_entity(item, saved)
}

struct TankDisplay {
    shell: i32,
    fluid: Option<(u32, i32)>,
}

type Displays = HashMap<(usize, Pos), TankDisplay>;
static DISPLAY: LazyLock<Mutex<Displays>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn take_display(world: World<'_>, pos: Pos) -> Option<TankDisplay> {
    DISPLAY.lock().ok()?.remove(&(world.id(), pos))
}

impl TankDisplay {
    fn remove(self, world: World<'_>) {
        if let Ok(displays) = block_displays::require() {
            displays.remove(world, self.shell);
            if let Some((_, handle)) = self.fluid {
                displays.remove(world, handle);
            }
        }
    }
}

pub(crate) fn tick(world: World<'_>, events: &[ContentEvent]) {
    for event in events {
        if tier_at(event.state).is_none() && tier_at(event.previous).is_none() {
            continue;
        }
        if event.reason == content::UNLOADED {
            if let Some(display) = take_display(world, event.position) {
                display.remove(world);
            }
        } else {
            refresh(world, event.position);
        }
    }
}

fn transform(pos: Pos, inset: f64, width: f32, height: f32) -> BlockDisplay {
    BlockDisplay {
        position: [
            f64::from(pos.x) + inset,
            f64::from(pos.y) + 0.125,
            f64::from(pos.z) + inset,
        ],
        translation: [0.0; 3],
        rotation: [0.0, 0.0, 0.0, 1.0],
        scale: [width, height, width],
        transform_interpolation: 0,
        position_interpolation: 0,
        brightness: -1,
    }
}

fn refresh(world: World<'_>, pos: Pos) {
    let (Some(api), Ok(displays)) = (API.get(), block_displays::require()) else {
        return;
    };
    let previous = take_display(world, pos);
    let Some((_, tank)) = snapshot(world, pos) else {
        if let Some(display) = previous {
            display.remove(world);
        }
        return;
    };
    let display = || {
        let mut display = if let Some(previous) = previous {
            previous
        } else {
            // Keep the recessed collision shape and render the shell on the vanilla glass layer.
            let glass = api.content.state("minecraft:glass")?;
            let shell = displays.spawn(world, glass, &transform(pos, 0.0625, 0.875, 0.75))?;
            TankDisplay { shell, fluid: None }
        };
        let model = match tank.fluid.as_str() {
            "minecraft:water" => "minecraft:blue_concrete",
            "minecraft:lava" => "minecraft:orange_concrete",
            _ => "minecraft:cyan_concrete",
        };
        let fluid = (tank.amount != 0)
            .then(|| api.content.state(model))
            .flatten();
        let geometry = transform(
            pos,
            0.08,
            0.84,
            0.75 * tank.amount as f32 / tank.tier.capacity as f32,
        );
        if let Some((old, handle)) = display.fluid
            && (fluid != Some(old) || !displays.update(world, handle, &geometry))
        {
            displays.remove(world, handle);
            display.fluid = None;
        }
        if display.fluid.is_none()
            && let Some(state) = fluid
        {
            display.fluid = displays
                .spawn(world, state, &geometry)
                .map(|handle| (state, handle));
        }
        Some(display)
    };
    if let Some(display) = display()
        && let Ok(mut handles) = DISPLAY.lock()
    {
        handles.insert((world.id(), pos), display);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_partially_and_rejects_incompatible_fluid_without_mutating() {
        let saved = fastnbt::to_bytes(&Compound::from([(
            "id".into(),
            Value::String("sophisticatedstorage:tank".into()),
        )]))
        .expect("serialize tank");
        let mut tank = Tank::read(&saved).expect("open tank");
        assert_eq!(tank.exchange("minecraft:water", 7_900, true), 7_900);
        assert_eq!(tank.exchange("minecraft:lava", 100, true), 0);
        assert_eq!(tank.exchange("minecraft:water", 200, true), 100);
        let mut tank = Tank::read(&tank.encode().expect("save full tank")).expect("reload tank");
        assert_eq!(tank.exchange("minecraft:water", 9_000, false), 8_000);
        let empty = Tank::read(&tank.encode().expect("save emptied tank")).expect("reload tank");
        assert!(empty.fluid.is_empty());
        assert_eq!(empty.amount, 0);
    }
}
