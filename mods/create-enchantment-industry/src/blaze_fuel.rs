//! Fabric CEI 2.5.4 Blaze Enchanter fuel and directional heat states.
use crate::{blaze_automation::Machine, blaze_cues, blaze_display, classic_enchanting};
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    block_output::{self, BlockOutputs, CellEdit},
    content::{
        self, Block, BlockMaterial, Content, ContentEvent, EntitySnapshot, Placement, ShapeBox,
        State, World, WorldExtension,
    },
    interaction::{BlockUseResult, UseBlock},
};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

const ID: &str = "create_enchantment_industry:blaze_enchanter";
const FORGER: &str = "create_enchantment_industry:blaze_forger";
const CLASSIC: &str = "create_enchantment_industry:classic_blaze_enchanter";
const XP: &str = "create_enchantment_industry:experience";
const CAPACITY: u32 = 4000;
const FACES: [&str; 4] = ["north", "east", "south", "west"];
const HEATS: [&str; 4] = ["smouldering", "fading", "kindled", "seething"];
type Tag = HashMap<String, Value>;
static CONTENT: OnceLock<Content> = OnceLock::new();
static DROPS: OnceLock<BlockOutputs> = OnceLock::new();
static STATES: OnceLock<HashMap<u32, (Machine, usize, usize)>> = OnceLock::new();
type Loaded = HashMap<Pos, blaze_display::FloatingStacks>;
static LOADED: LazyLock<Mutex<HashMap<usize, Loaded>>> = LazyLock::new(Mutex::default);

fn properties(face: usize, heat: usize) -> String {
    format!("blaze={},facing={}", HEATS[heat], FACES[face])
}
pub(super) fn state(machine: Machine, face: usize, heat: usize) -> Option<u32> {
    let id = match machine {
        Machine::Enchanter => ID,
        Machine::Forger => FORGER,
        Machine::Classic => CLASSIC,
    };
    CONTENT
        .get()?
        .state(&format!("{id}[{}]", properties(face, heat)))
}
pub(super) fn kind(id: u32) -> Option<(Machine, usize, usize)> {
    STATES
        .get_or_init(|| {
            [Machine::Enchanter, Machine::Forger, Machine::Classic]
                .into_iter()
                .flat_map(|machine| {
                    (0..4).flat_map(move |face| {
                        (0..4).filter_map(move |heat| {
                            Some((state(machine, face, heat)?, (machine, face, heat)))
                        })
                    })
                })
                .collect()
        })
        .get(&id)
        .copied()
}
pub fn is_state(id: u32) -> bool {
    kind(id).is_some()
}
pub fn is_forger(id: u32) -> bool {
    kind(id).is_some_and(|(machine, _, _)| machine == Machine::Forger)
}
pub fn place(ctx: Placement<'_>) -> Option<u32> {
    state(
        kind(ctx.state)?.0,
        ((ctx.yaw / 90.).round() as i32).rem_euclid(4) as usize,
        0,
    )
}
pub fn require(c: Content) -> Result<(), InterfaceUnavailable> {
    blaze_cues::require()?;
    blaze_display::require()?;
    c.require_extension(WorldExtension::ContentEntityReplacement)?;
    c.require_extension(WorldExtension::Surface)?;
    moddedmc_api::stacks::require()?
        .require_extension(moddedmc_api::stacks::StacksExtension::Component)?;
    moddedmc_api::player_transactions::require()?;
    let drops = block_output::require()?;
    drops.require_break_drops()?;
    let _ = DROPS.set(drops);
    classic_enchanting::load_settings();
    let _ = CONTENT.set(c);
    Ok(())
}
pub fn register(c: Content, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let props: Vec<_> = (0..4)
        .flat_map(|face| (0..4).map(move |heat| properties(face, heat)))
        .collect();
    let states: Vec<_> = props
        .iter()
        .enumerate()
        .map(|(i, properties)| State {
            properties,
            physical: "minecraft:copper_block",
            model: "create:block/blaze_burner/block",
            rotating_model: "",
            x: 0,
            y: (i / 4) as i16 * 90,
            orientation: [0., 0., 0., 1.],
            shape: &[ShapeBox {
                min: [1, 0, 1],
                max: [15, 14, 15],
            }],
        })
        .collect();
    for (id, display_name, item_model) in [
        (
            ID,
            "Blaze Enchanter",
            "create_enchantment_industry:item/blaze_enchanter",
        ),
        (
            FORGER,
            "Blaze Forger",
            "create_enchantment_industry:item/blaze_forger",
        ),
        (
            CLASSIC,
            "Classic Blaze Enchanter",
            "create_enchantment_industry:item/classic_blaze_enchanter",
        ),
    ] {
        c.add_block(
            reg,
            &Block {
                id,
                display_name,
                entity: id,
                item_model,
                states: &states,
            },
            Some(crate::grindstone_machine::place),
        )?;
        c.set_block_material(
            reg,
            id,
            &BlockMaterial {
                template: "minecraft:iron_block",
                hardness: None,
                map_color: None,
            },
        )?;
        if id == CLASSIC && !classic_enchanting::enabled() {
            continue;
        }
        let arm = moddedmc_api::services::create_arm_io::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        for properties in &props {
            let selector = format!("{id}[{properties}]");
            if !arm.declare_state(
                &selector,
                crate::blaze_automation::arm_insert,
                crate::blaze_automation::propose_arm_extract,
            ) {
                return Err(RegistrationError::InvalidDefinition);
            }
            if id == CLASSIC {
                let offer = if properties.starts_with("blaze=seething,") {
                    classic_enchanting::direct_input::<true>
                } else {
                    classic_enchanting::direct_input::<false>
                };
                if !crate::drain_processing::declare_direct_input(&selector, offer) {
                    return Err(RegistrationError::InvalidDefinition);
                }
                if !classic_enchanting::declare_direct_output(&selector) {
                    return Err(RegistrationError::InvalidDefinition);
                }
            }
        }
    }
    Ok(())
}

fn compound(v: &Value) -> Option<&Tag> {
    if let Value::Compound(t) = v {
        Some(t)
    } else {
        None
    }
}
fn amounts(data: &Tag, capacity: u32) -> Option<[u32; 2]> {
    let Some(tanks) = data.get("Tanks") else {
        return Some([0; 2]);
    };
    let Value::List(tanks) = tanks else {
        return None;
    };
    if tanks.len() != 2 {
        return None;
    }
    let mut amounts = [0; 2];
    for (i, tank) in tanks.iter().enumerate() {
        let content = compound(compound(tank)?.get("TankContent")?)?;
        let Some(fluid) = content.get("Fluid") else {
            continue;
        };
        let fluid = compound(fluid)?;
        if !matches!(fluid.get("id"), Some(Value::String(id)) if id == XP) {
            return None;
        }
        let Value::Int(amount) = fluid.get("amount")? else {
            return None;
        };
        amounts[i] = u32::try_from(*amount).ok().filter(|n| *n <= capacity)?;
    }
    Some(amounts)
}
fn store(data: &mut Tag, amounts: [u32; 2]) -> Option<()> {
    let Value::List(tanks) = data.entry("Tanks".into()).or_insert_with(|| {
        Value::List(vec![
            fastnbt::nbt!({"TankContent":{}}),
            fastnbt::nbt!({"TankContent":{}}),
        ])
    }) else {
        return None;
    };
    if tanks.len() != 2 {
        return None;
    }
    for (tank, amount) in tanks.iter_mut().zip(amounts) {
        let Value::Compound(segment) = tank else {
            return None;
        };
        let Value::Compound(content) = segment.get_mut("TankContent")? else {
            return None;
        };
        if amount == 0 {
            content.remove("Fluid");
        } else if let Some(Value::Compound(fluid)) = content.get_mut("Fluid") {
            fluid.insert("amount".into(), Value::Int(amount as i32));
        } else {
            content.insert(
                "Fluid".into(),
                fastnbt::nbt!({"id":XP,"amount":amount as i32}),
            );
        }
    }
    Some(())
}
fn capacity(machine: Machine) -> u32 {
    if machine == Machine::Classic {
        classic_enchanting::capacity()
    } else {
        CAPACITY
    }
}
fn heat([ordinary, special]: [u32; 2], capacity: u32) -> usize {
    // In Fabric the released comparison divides mB by raw tank capacity (81 units/mB).
    if special > 0 {
        3
    } else if ordinary == 0 {
        0
    } else if f64::from(ordinary) / (f64::from(capacity) * 81.) < 0.0125 {
        1
    } else {
        2
    }
}
fn creative(data: &Tag) -> bool {
    matches!(data.get("isCreative"), Some(Value::Byte(1)))
}

// The Fabric implementation swaps only the selected tank's handler. A live
// kindled -> seething transition therefore leaves the normal tank creative,
// until a fresh block entity is constructed from its saved data.
fn creative_tanks(
    data: &mut Tag,
    amounts: &mut [u32; 2],
    heat: usize,
    capacity: u32,
    reload: bool,
) {
    if reload {
        data.remove("CreativeNormal");
    }
    match heat {
        2 => amounts[0] = capacity,
        3 => amounts[1] = capacity,
        _ => {
            data.remove("CreativeNormal");
            *amounts = [0, 0];
        }
    }
}
fn fuel(id: &str) -> Option<(usize, u32)> {
    Some(match id {
        "create:experience_nugget" | "ars_nouveau:experience_gem" => (0, 3),
        "create:experience_block" => (0, 27),
        "ars_nouveau:greater_experience_gem" | "create_sa:heap_of_experience" => (0, 12),
        "mysticalagriculture:experience_droplet" => (0, 10),
        "create_enchantment_industry:experience_cake" => (1, 1000),
        "create_enchantment_industry:experience_cake_slice" => (1, 250),
        "create_enchantment_industry:super_experience_block" => (1, 27),
        "create_enchantment_industry:super_experience_nugget" => (1, 3),
        _ => return None,
    })
}
fn insert(
    amounts: &mut [u32; 2],
    index: usize,
    quantity: u32,
    capacity: u32,
    partial: bool,
) -> bool {
    let available = capacity - amounts[index];
    if available == 0 || (!partial && available < quantity) {
        return false;
    }
    amounts[index] += quantity.min(available);
    true
}
fn refuel(
    machine: Machine,
    data: &mut Tag,
    current: usize,
    creative_fuel: bool,
    ordinary_fuel: Option<(usize, u32)>,
    partial: bool,
) -> Option<usize> {
    let capacity = capacity(machine);
    let mut amounts = amounts(data, capacity)?;
    let next = if creative_fuel {
        let next = match current {
            0 | 1 => 2,
            2 => 3,
            _ => 0,
        };
        if creative(data) && current == 2 {
            data.insert("CreativeNormal".into(), Value::Byte(1));
        }
        data.insert("isCreative".into(), Value::Byte(1));
        creative_tanks(data, &mut amounts, next, capacity, false);
        next
    } else {
        if creative(data) {
            return None;
        }
        let (index, quantity) = ordinary_fuel?;
        if !insert(&mut amounts, index, quantity, capacity, partial) {
            return None;
        }
        heat(amounts, capacity)
    };
    store(data, amounts)?;
    Some(next)
}

pub(super) enum ArmFuel {
    NotFuel,
    Rejected,
    Accepted {
        heat: usize,
        returned: Option<&'static str>,
    },
}

/// Unlike hand fuelling, arm fuelling must accept the entire fuel value.
pub(super) fn arm_fuel(
    machine: Machine,
    data: &mut Tag,
    current: usize,
    id: &str,
    count: i32,
) -> ArmFuel {
    let creative_fuel = id == "create:creative_blaze_cake";
    let bucket = id == "create_enchantment_industry:experience_bucket";
    let ordinary_fuel = if bucket { Some((0, 1000)) } else { fuel(id) };
    if !creative_fuel && ordinary_fuel.is_none() {
        return ArmFuel::NotFuel;
    }
    if count <= 0 || (bucket && count != 1) {
        return ArmFuel::Rejected;
    }
    match refuel(machine, data, current, creative_fuel, ordinary_fuel, false) {
        Some(heat) => ArmFuel::Accepted {
            heat,
            returned: bucket.then_some("minecraft:bucket"),
        },
        None => ArmFuel::Rejected,
    }
}
fn commit(world: World<'_>, pos: Pos, old: &EntitySnapshot, data: &Tag, heat: usize) -> bool {
    let Some((machine, face, _)) = kind(old.state) else {
        return false;
    };
    let Some(target) = state(machine, face, heat) else {
        return false;
    };
    let Ok(bytes) = fastnbt::to_bytes(data) else {
        return false;
    };
    if target == old.state {
        world.compare_entity(pos, old, &bytes)
    } else {
        world.compare_replace_entity(pos, old, target, Some(&bytes))
    }
}

/// The unredirected strike destroys the machine without its block-item loot.
/// Drop its original inventory, never the proposed (unpaid) processing output.
fn abort_without_rod(world: World<'_>, pos: Pos, old: &EntitySnapshot, machine: Machine) -> bool {
    static MISSING_BURNER: std::sync::Once = std::sync::Once::new();
    static REJECTED_DROP: std::sync::Once = std::sync::Once::new();
    let Some(destination) = CONTENT
        .get()
        .and_then(|c| c.state("create:lit_blaze_burner[flame_type=regular]"))
    else {
        // The exact itemless block is a separate Create dependency (#1255).
        MISSING_BURNER.call_once(|| {
            moddedmc_api::warn("CEI unredirected strike: lit burner is not registered")
        });
        return false;
    };
    let Ok(data) = fastnbt::from_bytes::<Tag>(&old.nbt) else {
        return false;
    };
    let keys: &[&str] = if machine == Machine::Forger {
        &["Input0", "Input1", "Output0", "Output1"]
    } else {
        &["HeldItem"]
    };
    let Ok(stacks) = keys
        .iter()
        .filter_map(|key| data.get(*key))
        .map(fastnbt::to_bytes)
        .collect::<Result<Vec<_>, _>>()
    else {
        return false;
    };
    let stacks: Vec<_> = stacks.iter().map(Vec::as_slice).collect();
    let committed = DROPS.get().is_some_and(|drops| {
        drops.break_drops(
            world,
            CellEdit {
                position: pos,
                state: old.state,
                incarnation: old.incarnation,
                expected: Some(&old.nbt),
                replacement_state: destination,
                replacement: None,
            },
            &stacks,
        )
    });
    if !committed {
        REJECTED_DROP.call_once(|| {
            moddedmc_api::warn("CEI unredirected strike: durable block-output transaction rejected")
        });
    }
    committed
}
pub fn use_block(ctx: &mut UseBlock<'_>) -> BlockUseResult {
    let Some((machine, _, current)) = kind(ctx.state) else {
        return BlockUseResult::Pass;
    };
    if machine == Machine::Classic && !classic_enchanting::enabled() {
        return BlockUseResult::Pass;
    }
    if ctx.stack.count() == 0 {
        return interact(machine, ctx, current);
    }
    let Some(stack) = ctx
        .stack
        .read()
        .and_then(|b| fastnbt::from_bytes::<Tag>(&b).ok())
    else {
        return BlockUseResult::Pass;
    };
    let Some(Value::String(id)) = stack.get("id") else {
        return BlockUseResult::Pass;
    };
    let creative_fuel = id == "create:creative_blaze_cake";
    let ordinary_fuel = fuel(id);
    if !creative_fuel && ordinary_fuel.is_none() {
        return interact(machine, ctx, current);
    }
    let Some(old) = ctx
        .world
        .entity_snapshot(ctx.position)
        .filter(|s| s.state == ctx.state)
    else {
        return BlockUseResult::Fail;
    };
    let Ok(mut data) = fastnbt::from_bytes::<Tag>(&old.nbt) else {
        return BlockUseResult::Fail;
    };
    if amounts(&data, capacity(machine)).is_none() {
        return BlockUseResult::Fail;
    }
    let Some(next) = refuel(
        machine,
        &mut data,
        current,
        creative_fuel,
        ordinary_fuel,
        true,
    ) else {
        return BlockUseResult::Pass;
    };
    if !commit(ctx.world, ctx.position, &old, &data, next) {
        return BlockUseResult::Fail;
    }
    if !ctx.creative {
        ctx.stack.shrink(1);
    }
    BlockUseResult::Success
}

fn interact(machine: Machine, ctx: &mut UseBlock<'_>, heat: usize) -> BlockUseResult {
    match machine {
        Machine::Enchanter => crate::blaze_enchanting::interact(ctx, heat),
        Machine::Forger => crate::blaze_forger::interact(ctx),
        Machine::Classic => classic_enchanting::interact(ctx, heat),
    }
}

pub fn tick(world: World<'_>, ticks: u64, events: &[ContentEvent]) {
    let mut worlds = LOADED.lock().unwrap_or_else(PoisonError::into_inner);
    let loaded = worlds.entry(world.id()).or_default();
    for event in events {
        if event.reason == content::UNLOADED {
            if let Some(mut displays) = loaded.remove(&event.position) {
                displays.clear(world);
            }
            if kind(event.previous).is_some_and(|(machine, _, _)| machine == Machine::Classic)
                || kind(event.state).is_some_and(|(machine, _, _)| machine == Machine::Classic)
            {
                classic_enchanting::track_output(world, event.position, None);
            }
        } else if matches!(
            event.reason,
            content::LOADED | content::STATE_CHANGED | content::MOVED_STATE_CHANGED
        ) {
            let classic =
                kind(event.state).is_some_and(|(machine, _, _)| machine == Machine::Classic);
            if !classic
                && kind(event.previous).is_some_and(|(machine, _, _)| machine == Machine::Classic)
            {
                classic_enchanting::track_output(world, event.position, None);
            }
            if is_state(event.state) {
                loaded.entry(event.position).or_default();
                if event.reason == content::LOADED
                    && let Some(old) = world.entity_snapshot(event.position)
                    && let Some((_, _, heat)) = kind(old.state)
                    && let Ok(mut data) = fastnbt::from_bytes::<Tag>(&old.nbt)
                    && creative(&data)
                    && let Some((machine, _, _)) = kind(old.state)
                    && let Some(mut amounts) = amounts(&data, capacity(machine))
                {
                    creative_tanks(&mut data, &mut amounts, heat, capacity(machine), true);
                    if store(&mut data, amounts).is_some() {
                        commit(world, event.position, &old, &data, heat);
                    }
                }
            } else {
                if let Some(mut displays) = loaded.remove(&event.position) {
                    displays.clear(world);
                }
            }
        }
    }
    let viewers = !loaded.is_empty() && blaze_display::has_viewers(world);
    loaded.retain(|&pos, displays| {
        let Some(old) = world.entity_snapshot(pos) else {
            displays.clear(world);
            return false;
        };
        let Some((machine, _, current)) = kind(old.state) else {
            displays.clear(world);
            return false;
        };
        if !viewers {
            displays.clear(world);
        }
        if let Ok(mut data) = fastnbt::from_bytes::<Tag>(&old.nbt)
            && let Some(mut amounts) = amounts(&data, capacity(machine))
        {
            let is_creative = creative(&data);
            // Use effective dimension flags and the loaded motion-blocking heightmap.
            let needs_lightning = current == 3
                && (if machine == Machine::Forger {
                    crate::blaze_forger::needs_lightning_check(&data)
                } else {
                    data.contains_key("HeldItem") && !data.contains_key("ActiveEnchanting")
                });
            let blocked = if needs_lightning {
                let Some(target) = crate::lightning_charge::strike_target(world, pos) else {
                    return true;
                };
                target != Some(pos)
            } else {
                false
            };
            // Completion removes the active operation. Preserve its frozen flags
            // until the guarded world write has actually succeeded.
            let (special_operation, transcendent_operation) =
                if let Some(Value::Compound(active)) = data.get("ActiveEnchanting") {
                    (
                        active.get("Special") == Some(&Value::Byte(1)),
                        active.get("Transcendent") == Some(&Value::Byte(1)),
                    )
                } else {
                    (false, false)
                };
            let forger_flags = if machine == Machine::Forger {
                crate::blaze_forger::completion_flags(&data)
            } else {
                (false, false)
            };
            let outcome = match machine {
                Machine::Forger => crate::blaze_forger::tick(
                    &mut data,
                    &mut amounts,
                    current,
                    is_creative,
                    blocked,
                ),
                Machine::Enchanter => crate::blaze_enchanting::tick(
                    &mut data,
                    &mut amounts,
                    current,
                    is_creative,
                    blocked,
                ),
                Machine::Classic => {
                    classic_enchanting::tick(&mut data, &mut amounts, current, is_creative, blocked)
                }
            };
            let next = if is_creative {
                current
            } else {
                heat(amounts, capacity(machine))
            };
            if machine == Machine::Classic {
                // Data-command replacement may refresh the entity incarnation
                // without changing its state. Publish only candidate outputs,
                // using the live snapshot already read by this tick.
                let candidate =
                    data.contains_key("HeldItem") && !data.contains_key("ActiveEnchanting");
                classic_enchanting::track_output(world, pos, candidate.then_some(old.incarnation));
            }
            let committed = if outcome.changed() || next != current {
                if store(&mut data, amounts).is_none() {
                    false
                } else if outcome == blaze_cues::TickOutcome::Strike {
                    match crate::lightning_charge::strike_target(world, pos) {
                        Some(Some(target)) => {
                            let Some(rod) = crate::lightning_charge::redirect(world, target) else {
                                return true;
                            };
                            if let Some(rod) = rod {
                                let committed = commit(world, pos, &old, &data, next);
                                if committed && !crate::lightning_charge::spawn(world, rod) {
                                    moddedmc_api::warn("CEI committed special processing but the lightning target became unavailable");
                                }
                                committed
                            } else {
                                if abort_without_rod(world, pos, &old, machine) {
                                    if machine != Machine::Classic {
                                        crate::advancements::fire_owner(world, &data, crate::advancements::OSHA);
                                    }
                                    if !crate::lightning_charge::spawn(world, target) {
                                        moddedmc_api::warn("CEI committed special processing but the lightning target became unavailable");
                                    }
                                    displays.clear(world);
                                    if machine == Machine::Classic {
                                        classic_enchanting::track_output(world, pos, None);
                                    }
                                    return false;
                                }
                                false
                            }
                        }
                        Some(None) => commit(world, pos, &old, &data, next),
                        None => false,
                    }
                } else {
                    commit(world, pos, &old, &data, next)
                }
            } else {
                true
            };
            if committed
                && matches!(outcome, blaze_cues::TickOutcome::Completed | blaze_cues::TickOutcome::Strike)
            {
                match machine {
                    Machine::Enchanter => crate::blaze_enchanting::award_completion(world, &data, special_operation),
                    Machine::Forger => crate::blaze_forger::award_completion(world, &data, forger_flags),
                    Machine::Classic => {
                        if transcendent_operation {
                            crate::advancements::fire_owner(world, &data, crate::advancements::TRANSCENDENT);
                        }
                    }
                }
                blaze_cues::completed(world, pos, machine);
            }
            if viewers && committed {
                displays.render(world, pos, machine, &data, ticks);
            }
        } else {
            displays.clear(world);
        }
        true
    });
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn released_heat_and_partial_fuel() {
        assert_eq!(heat([0, 0], 4000), 0);
        assert_eq!(heat([4000, 0], 4000), 1);
        assert_eq!(heat([0, 1], 4000), 3);
        let mut amounts = [3999, 0];
        assert!(!insert(&mut amounts, 0, 3, 4000, false));
        assert!(insert(&mut amounts, 0, 3, 4000, true));
        assert!(!insert(&mut amounts, 0, 3, 4000, true));
        assert_eq!(amounts, [4000, 0]);
        let mut data = Tag::new();
        store(&mut data, amounts).unwrap();
        assert_eq!(super::amounts(&data, 4000), Some(amounts));
        assert_eq!(heat([5999, 0], 6000), 1);
        assert_eq!(heat([6075, 0], 6000), 2);
        let mut amounts = [5999, 0];
        assert!(insert(&mut amounts, 0, 3, 6000, true));
        assert_eq!(amounts, [6000, 0]);
        assert!(
            super::amounts(
                &fastnbt::from_bytes(
                    &fastnbt::to_bytes(&Tag::from([(
                        "Tanks".into(),
                        Value::List(vec![
                            fastnbt::nbt!({"TankContent":{"Fluid":{"id":XP,"amount":6000}}}),
                            fastnbt::nbt!({"TankContent":{}}),
                        ])
                    ),]))
                    .unwrap()
                )
                .unwrap(),
                6000
            )
            .is_some()
        );
    }

    #[test]
    fn arm_requires_full_fuel_and_preserves_recognized_rejection() {
        let mut data = Tag::new();
        store(&mut data, [3999, 0]).unwrap();
        let old = data.clone();
        assert!(matches!(
            arm_fuel(
                Machine::Enchanter,
                &mut data,
                1,
                "create:experience_nugget",
                2
            ),
            ArmFuel::Rejected
        ));
        assert_eq!(data, old);
        assert!(matches!(
            arm_fuel(Machine::Enchanter, &mut data, 1, "minecraft:stick", 1),
            ArmFuel::NotFuel
        ));
        assert!(matches!(
            arm_fuel(
                Machine::Enchanter,
                &mut data,
                1,
                "create_enchantment_industry:super_experience_nugget",
                2
            ),
            ArmFuel::Accepted {
                heat: 3,
                returned: None
            }
        ));
        assert_eq!(amounts(&data, 4000), Some([3999, 3]));
        let mut data = Tag::new();
        assert!(matches!(
            arm_fuel(
                Machine::Enchanter,
                &mut data,
                0,
                "create_enchantment_industry:experience_bucket",
                1
            ),
            ArmFuel::Accepted {
                returned: Some("minecraft:bucket"),
                ..
            }
        ));
        assert_eq!(amounts(&data, 4000), Some([1000, 0]));
    }

    #[test]
    fn creative_reload_reconstructs_only_selected_handler() {
        let mut data = Tag::from([("CreativeNormal".into(), Value::Byte(1))]);
        let mut amounts = [4000, 0];
        creative_tanks(&mut data, &mut amounts, 3, 4000, false);
        assert_eq!(amounts, [4000, 4000]);
        assert!(data.contains_key("CreativeNormal"));
        creative_tanks(&mut data, &mut amounts, 3, 4000, true);
        assert_eq!(amounts, [4000, 4000]);
        assert!(!data.contains_key("CreativeNormal"));
        creative_tanks(&mut data, &mut amounts, 0, 4000, true);
        assert_eq!(amounts, [0, 0]);
    }
}
