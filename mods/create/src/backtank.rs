//! Create 6.0.10 pressurized backtanks and their charging blocks.

use std::{collections::HashMap, sync::OnceLock};

use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{
        self, Block, Content, ContentEvent, NativeBlockDrop, NativeBlockLootResult, Placement,
        ShapeBox, State, World,
    },
    crafting::{Finish, Finished},
    effects::{SOUND_BLOCKS, SOUND_NEUTRAL, SOUND_PLAYERS},
    enchantments::{self, Enchantments},
    entities::Entity,
    interaction::{BlockItemPlaced, BlockUseResult, UseBlock},
    items,
    player_transactions::{self, BlockEntityEdit, SlotEdit},
    stacks::ItemDisplay,
};

// Original Java registration includes the existing banktank_air spelling.
use crate::release_scalar_components::{
    BACKTANK_AIR as AIR_COMPONENT, read_backtank_air, write_backtank_air, write_stack_backtank_air,
};
use crate::{
    CONTENT, CRAFTING, DIRECTIONS, EFFECTS, KineticData, StateIds, WRENCH, advancements,
    belt_tunnel::read,
    display_model::ModelDisplay,
    kinetics::{Kind, Kinetics},
    nearest_looking_direction,
    steam_engine::{compose, rotate_vector, spin},
};

pub(crate) const COPPER: &str = "create:copper_backtank";
pub(crate) const NETHERITE: &str = "create:netherite_backtank";
const CHEST_SLOT: u32 = 38;
const CUSTOM_DATA: &str = "minecraft:custom_data";
const AIR_WARNING: &str = "create:backtank_warning";
const ROTATIONS: [i16; 4] = [0, 180, 270, 90];
const SHAPE: [ShapeBox; 2] = [
    ShapeBox {
        min: [3, 0, 3],
        max: [13, 12, 13],
    },
    ShapeBox {
        min: [5, 12, 5],
        max: [11, 16, 11],
    },
];
type Compound = HashMap<String, Value>;
static ENCHANTMENTS: OnceLock<Enchantments> = OnceLock::new();
const UPGRADES: [&str; 2] = [
    "create:crafting/appliances/netherite_backtank",
    "create:crafting/appliances/netherite_backtank_from_netherite",
];

pub(crate) fn start() -> Result<(), moddedmc_api::InterfaceUnavailable> {
    let _ = ENCHANTMENTS.set(enchantments::require()?);
    Ok(())
}

fn variants() -> impl Iterator<Item = (u8, bool, String)> {
    [2, 5, 3, 4].into_iter().flat_map(|face| {
        [false, true].into_iter().map(move |wet| {
            (
                face,
                wet,
                format!("facing={},waterlogged={wet}", DIRECTIONS[usize::from(face)]),
            )
        })
    })
}

pub(crate) fn register(content: Content, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let defaults =
        items::require_block_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (id, name, material) in [
        (COPPER, "Copper Backtank", "minecraft:copper_block"),
        (NETHERITE, "Netherite Backtank", "minecraft:netherite_block"),
    ] {
        let path = id.trim_start_matches("create:");
        let model = format!("create:block/{path}/block");
        let shaft = format!("create:block/{path}/block_shaft_input");
        let states: Vec<_> = variants().collect();
        let states: Vec<_> = states
            .iter()
            .map(|(face, _, props)| State {
                properties: props,
                physical: material,
                model: &model,
                rotating_model: &shaft,
                x: 0,
                y: ROTATIONS[usize::from(face - 2)],
                orientation: crate::relay_orientation(1),
                shape: &SHAPE,
            })
            .collect();
        content.add_block(
            reg,
            &Block {
                id,
                display_name: name,
                entity: "create:backtank",
                item_model: &format!("create:block/{path}/item"),
                states: &states,
            },
            Some(crate::placed_state),
        )?;
        let netherite = id == NETHERITE;
        let attributes: Vec<_> = [
            ("minecraft:armor", if netherite { 8.0 } else { 3.0 }),
            (
                "minecraft:armor_toughness",
                if netherite { 3.0 } else { 0.0 },
            ),
            (
                "minecraft:knockback_resistance",
                if netherite { 0.1 } else { 0.0 },
            ),
        ]
        .into_iter()
        .filter(|&(_, amount)| amount > 0.0)
        .map(|(ty, amount)| {
            fastnbt::nbt!({
                "id": "minecraft:armor.chestplate",
                "type": ty,
                "amount": amount,
                "operation": "add_value",
                "slot": "chest"
            })
        })
        .collect();
        let equip_sound = if netherite {
            "minecraft:item.armor.equip_netherite"
        } else {
            "minecraft:item.armor.equip_gold"
        };
        let mut components = HashMap::from([
            ("minecraft:max_stack_size", Value::Int(1)),
            (
                "minecraft:enchantable",
                fastnbt::nbt!({
                    "value": if netherite {
                        15i32
                    } else {
                        crate::release_tool_properties::COPPER_ARMOR_PROFILE.enchantability
                    }
                }),
            ),
            (
                "minecraft:equippable",
                fastnbt::nbt!({"slot":"chest","equip_sound":equip_sound,"asset_id":"create:backtank"}),
            ),
            ("minecraft:attribute_modifiers", Value::List(attributes)),
        ]);
        if netherite {
            components.insert(
                "minecraft:damage_resistant",
                fastnbt::nbt!({"types":"#minecraft:is_fire"}),
            );
        }
        let bytes = fastnbt::to_bytes(&fastnbt::nbt!({
            "id": "minecraft:paper",
            "components": components
        }))
        .map_err(|_| RegistrationError::InvalidDefinition)?;
        defaults.set(reg, id, &bytes)?;
    }
    content.on_native_block_loot(reg, customize_drop)?;
    CRAFTING
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .finish_recipes(reg, &UPGRADES, finish_upgrade)
}

fn finish_upgrade(context: &Finish<'_>) -> Option<Finished> {
    let mut result = fastnbt::from_bytes::<Compound>(context.result).ok()?;
    let Some(Value::Compound(levels)) =
        result
            .get_mut("components")
            .and_then(|components| match components {
                Value::Compound(components) => components.get_mut("minecraft:enchantments"),
                _ => None,
            })
    else {
        return Some(Finished {
            result: context.result.to_vec(),
            remainders: Vec::new(),
        });
    };
    let registry = ENCHANTMENTS.get()?.snapshot(Some(NETHERITE))?;
    // The release's BacktankItem rejects durability enchantments.
    levels.retain(|id, _| {
        !matches!(id.as_str(), "minecraft:mending" | "minecraft:unbreaking")
            && registry.get(id).is_some_and(enchantments::Entry::supported)
    });
    Some(Finished {
        result: fastnbt::to_bytes(&result).ok()?,
        remainders: Vec::new(),
    })
}

pub(crate) fn add_states(content: Content, states: &mut StateIds) {
    for id in [COPPER, NETHERITE] {
        for (face, wet, props) in variants() {
            states.add(content, id, &props, Some(Kind::Backtank));
            if let Some(state) = states.lookup(&format!("{id}[{props}]")) {
                states.backtanks.insert(
                    state,
                    BacktankState {
                        id,
                        degrees: ROTATIONS[usize::from(face - 2)],
                        wet,
                    },
                );
            }
        }
    }
}

pub(crate) fn placed(args: &Placement<'_>, states: &StateIds, block: &str) -> Option<u32> {
    let facing = nearest_looking_direction(args.yaw, 0.0) ^ 1;
    let wet = states.wet(read(args.world, args.position));
    let face = DIRECTIONS[usize::from(facing)];
    states.lookup(&format!("{block}[facing={face},waterlogged={wet}]"))
}

pub(crate) fn placed_stack(context: &mut BlockItemPlaced<'_>) {
    if crate::states().and_then(|states| states.kind(context.state)) != Some(Kind::Backtank) {
        return;
    }
    let Ok(stack) = fastnbt::from_bytes::<Compound>(context.original) else {
        return;
    };
    let Some(mut data) = advancements::block_data(context.world, context.position) else {
        return;
    };
    let mut components = compound(stack.get("components"))
        .cloned()
        .unwrap_or_default();
    let capacity = compound(components.get("minecraft:enchantments"))
        .map_or(0, |enchants| integer(enchants.get("create:capacity")));
    let air = compound(components.get(CUSTOM_DATA))
        .map_or(0, |custom| read_backtank_air(custom).flatten().unwrap_or(0));
    if let Some(Value::Compound(custom)) = components.get_mut(CUSTOM_DATA) {
        custom.remove(AIR_COMPONENT);
        custom.remove(AIR_WARNING);
        if custom.is_empty() {
            components.remove(CUSTOM_DATA);
        }
    }
    data.insert("CapacityEnchantment".into(), Value::Int(capacity));
    data.insert("Air".into(), Value::Int(air));
    data.insert("Components".into(), Value::Compound(components));
    advancements::write_block_data(context.world, context.position, &data);
    advancements::record_placer(context.world, context.position, context.player);
}

fn compound(value: Option<&Value>) -> Option<&Compound> {
    match value {
        Some(Value::Compound(fields)) => Some(fields),
        _ => None,
    }
}

fn integer(value: Option<&Value>) -> i32 {
    match value {
        Some(Value::Int(value)) => *value,
        _ => 0,
    }
}

fn capacity_air(level: i32) -> i32 {
    let bonus = crate::server_settings::enchanted_backtank_capacity();
    crate::server_settings::backtank_air().saturating_add(bonus.saturating_mul(level.clamp(0, 255)))
}

fn max_air(data: &Compound) -> i32 {
    capacity_air(integer(data.get("CapacityEnchantment")))
}

/// One currently equipped, pressurized stack, read without modifying its components.
pub(crate) struct AirSource {
    slot: u32,
    air: i32,
    maximum: i32,
    before: Vec<u8>,
    stack: Compound,
}

pub(crate) struct PaidAir {
    pub slot: u32,
    pub expected: Vec<u8>,
    pub replacement: Vec<u8>,
    warnings: u8,
}

impl PaidAir {
    /// Emit the paired cues only after the actual equipment write succeeded.
    pub(crate) fn play(world: World<'_>, player: Entity<'_>, warnings: u8) {
        if warnings == 0 {
            return;
        }
        if let (Some(effects), Some(view)) = (EFFECTS.get(), player.view()) {
            let at = view.position.map(|coordinate| coordinate.floor() + 0.5);
            for _ in 0..warnings.count_ones() {
                effects.play_sound(
                    world,
                    at,
                    "minecraft:block.note_block.bass",
                    SOUND_PLAYERS,
                    1.0,
                    0.625,
                );
                effects.play_sound(world, at, "create:steam", SOUND_NEUTRAL, 0.5, 0.5);
            }
        }
    }

    pub(crate) const fn warnings(&self) -> u8 {
        self.warnings
    }

    pub(crate) fn edit(&self) -> SlotEdit<'_> {
        SlotEdit {
            slot: self.slot,
            expected: &self.expected,
            replacement: &self.replacement,
        }
    }
}

impl AirSource {
    /// The released warning thresholds are crossed only by a paid decrease.
    fn warning_flags(&self, cost: i32) -> u8 {
        let after = (self.air - cost).max(0);
        let crossed = |threshold: f32| self.air as f32 > threshold && after as f32 <= threshold;
        u8::from(crossed(self.maximum as f32 / 10.0)) | (u8::from(crossed(1.0)) << 1)
    }

    /// Keep the presentation cue in the same exact paid item update, but
    /// don't replay an older cue on a later debit.
    pub(crate) fn spend(mut self, units: i32) -> Option<PaidAir> {
        let warnings = self.warning_flags(units);
        let custom = write_stack_backtank_air(&mut self.stack, (self.air - units).max(0))?;
        if warnings == 0 {
            custom.remove(AIR_WARNING);
        } else {
            custom.insert(AIR_WARNING.into(), Value::Int(i32::from(warnings)));
        }
        Some(PaidAir {
            slot: self.slot,
            expected: self.before,
            replacement: fastnbt::to_bytes(&self.stack).ok()?,
            warnings,
        })
    }
}

/// The original armor supplier excludes carried/offhand stacks and sorts by remaining air.
pub(crate) fn first_air_source(player: moddedmc_api::entities::Entity<'_>) -> Option<AirSource> {
    equipped_air_sources(player).min_by_key(|source| source.air)
}

/// Lava still chooses the lowest pressurized tank, but only when at least
/// one equipped source has native fire resistance.
pub(crate) fn lava_air_source(
    player: moddedmc_api::entities::Entity<'_>,
) -> Option<(AirSource, bool)> {
    let mut resistant = false;
    let source = equipped_air_sources(player)
        .inspect(|source| {
            if !resistant {
                resistant = crate::release_armor::fire_resistant(&source.before);
            }
        })
        .min_by_key(|source| source.air)?;
    Some((source, resistant))
}

fn equipped_air_sources(
    player: moddedmc_api::entities::Entity<'_>,
) -> impl Iterator<Item = AirSource> {
    (36..=39).filter_map(move |slot| {
        let before = player.player_inventory_stack(slot)?;
        let stack = fastnbt::from_bytes::<Compound>(&before).ok()?;
        let (air, maximum) = pressure(&stack)?;
        Some(AirSource {
            slot,
            air,
            maximum,
            before,
            stack,
        })
    })
}

/// Actual positive pressure in a registered source, independent of which actor wears it.
fn pressure(stack: &Compound) -> Option<(i32, i32)> {
    let tags = crate::TAGS.get()?;
    let Value::String(id) = stack.get("id")? else {
        return None;
    };
    if !tags.contains("item", "create:pressurized_air_sources", id) {
        return None;
    }
    let parts = compound(stack.get("components"))?;
    let custom = compound(parts.get(CUSTOM_DATA))?;
    let capacity = compound(parts.get("minecraft:enchantments"))
        .map_or(0, |levels| integer(levels.get("create:capacity")));
    let maximum = capacity_air(capacity);
    let air = read_backtank_air(custom)
        .flatten()
        .unwrap_or(0)
        .min(maximum);
    (air > 0).then_some((air, maximum))
}

pub(crate) fn charged_fire_resistant_source(bytes: &[u8]) -> bool {
    crate::release_armor::fire_resistant(bytes)
        && fastnbt::from_bytes::<Compound>(bytes)
            .ok()
            .is_some_and(|stack| pressure(&stack).is_some())
}

/// Prepare a tool's air debit for the same transaction as its gameplay action.
pub(crate) fn spend_tool_air(
    player: moddedmc_api::entities::Entity<'_>,
    uses: i32,
) -> Option<PaidAir> {
    let cost = (crate::server_settings::backtank_air().checked_div(uses)?).max(1);
    first_air_source(player)?.spend(cost)
}

fn comparator(data: &Compound) -> u8 {
    let air = integer(data.get("Air")).max(0);
    if air == 0 {
        return 0;
    }
    let fraction = air as f32 / max_air(data) as f32;
    (f64::from(fraction) * 14.0 + 1.0).clamp(0.0, 15.0) as u8
}

pub(crate) fn comparator_output(world: World<'_>, pos: Pos, state: u32) -> u8 {
    if crate::states().and_then(|states| states.kind(state)) != Some(Kind::Backtank) {
        return 0;
    }
    advancements::block_data(world, pos)
        .as_ref()
        .map_or(0, comparator)
}

pub(crate) fn save_kinetics(world: World<'_>, pos: Pos, kinetic: &KineticData) -> bool {
    let Some(before) = world.entity_snapshot(pos) else {
        return false;
    };
    let Ok(old) = fastnbt::from_bytes::<Compound>(&before.nbt) else {
        return false;
    };
    let Ok(Value::Compound(mut fields)) = fastnbt::to_value(kinetic) else {
        return false;
    };
    fields.extend(old.into_iter().filter(|(key, _)| {
        matches!(
            key.as_str(),
            "Air" | "Timer" | "CapacityEnchantment" | "Components" | "Owner" | "Taken"
        )
    }));
    fastnbt::to_bytes(&fields).is_ok_and(|bytes| world.compare_entity(pos, &before, &bytes))
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct BacktankState {
    id: &'static str,
    degrees: i16,
    wet: bool,
}

#[derive(Default)]
pub(crate) struct Runtime {
    tanks: HashMap<Pos, Tank>,
}

struct Tank {
    state: BacktankState,
    previous: Option<(BacktankState, f32)>,
    cogs: ModelDisplay,
}

impl Runtime {
    pub(crate) fn event(&mut self, world: World<'_>, states: &StateIds, event: &ContentEvent) {
        if event.reason != content::UNLOADED
            && let Some(&state) = states.backtanks.get(&event.state)
        {
            self.tanks
                .entry(event.position)
                .and_modify(|tank| tank.state = state)
                .or_insert_with(|| Tank {
                    state,
                    previous: None,
                    cogs: ModelDisplay::default(),
                });
        } else if let Some(mut tank) = self.tanks.remove(&event.position) {
            tank.cogs.clear(world);
        }
    }

    pub(crate) fn tick(&mut self, world: World<'_>, kinetics: &Kinetics, time: u64) {
        for (&pos, tank) in &mut self.tanks {
            let Some(be) = kinetics.get(pos) else {
                continue;
            };
            let rpm = be.get_speed();
            let speed_changed = tank.previous.is_none_or(|(_, speed)| speed != rpm);
            tank.display(world, pos, rpm, time);
            if rpm != 0.0 {
                charge(world, pos, tank.state.wet, rpm.abs(), speed_changed);
            }
        }
    }
}

impl Tank {
    fn display(&mut self, world: World<'_>, pos: Pos, rpm: f32, time: u64) {
        // The pump cogs turn at a quarter of the input shaft's speed.
        let delta = rpm * std::f32::consts::TAU / (1200.0 * 4.0);
        let interval = (1.5 / delta.abs()).clamp(1.0, 5.0) as u64;
        let pose = Some((self.state, rpm));
        if self.previous == pose && (rpm == 0.0 || !time.is_multiple_of(interval)) {
            return;
        }
        self.previous = pose;
        let phase = ((time.saturating_add(interval) as f64 * f64::from(delta))
            % std::f64::consts::TAU) as f32;
        let facing = spin(1, -f32::from(self.state.degrees).to_radians());
        let rotation = spin(0, phase);
        let gear_pivot = [0.0, -1.5 / 16.0, 3.0 / 16.0];
        let spun_pivot = rotate_vector(rotation, gear_pivot);
        let pivot_adjustment = rotate_vector(
            facing,
            std::array::from_fn(|i| gear_pivot[i] - spun_pivot[i]),
        );
        let center = center(pos);
        let model = if self.state.id == COPPER {
            "create:moddedmc/parts/backtank/copper_cogs"
        } else {
            "create:moddedmc/parts/backtank/netherite_cogs"
        };
        self.cogs.show(
            world,
            model,
            &ItemDisplay {
                position: std::array::from_fn(|i| center[i] + f64::from(pivot_adjustment[i])),
                rotation: compose(facing, rotation),
                scale: 1.0,
                context: 0,
                interpolation: interval as i32,
            },
        );
    }
}

fn charge(world: World<'_>, pos: Pos, wet: bool, speed: f32, speed_changed: bool) {
    let Some(mut data) = advancements::block_data(world, pos) else {
        return;
    };
    if data.contains_key("Taken") {
        return;
    }
    if speed_changed && let Some(owner) = advancements::owner(&data) {
        let mut owner = Some(owner);
        if advancements::award_placer(world, pos, &mut owner, "create:backtank") {
            data.remove("Owner");
        }
    }
    if wet {
        return;
    }
    let air = integer(data.get("Air"));
    let max = max_air(&data);
    let timer = integer(data.get("Timer"));
    if timer > 0 {
        data.insert("Timer".into(), Value::Int(timer - 1));
        advancements::write_block_data(world, pos, &data);
        return;
    }
    if air == max {
        return;
    }
    let previous = comparator(&data);
    let air = (air.saturating_add(((speed as i32 - 100) / 20).clamp(1, 5))).min(max);
    data.insert("Air".into(), Value::Int(air));
    let timer = ((128.0 - speed / 5.0) as i32 - 108).clamp(0, 20);
    data.insert("Timer".into(), Value::Int(timer));
    if advancements::write_block_data(world, pos, &data) {
        if comparator(&data) != previous {
            world.update_comparator_output(pos);
        }
        if air == max
            && let Some(effects) = EFFECTS.get()
        {
            let origin = center(pos);
            effects.play_sound(world, origin, "create:confirm", SOUND_BLOCKS, 0.4, 1.0);
            for angle in (0..360).step_by(10) {
                let (sin, cos) = f64::from(angle).to_radians().sin_cos();
                let direction = [0.25 * cos, 0.1, 0.25 * sin];
                let norm = 0.25 / 0.25_f64.hypot(0.1);
                let start = std::array::from_fn(|i| origin[i] + direction[i] * norm);
                effects.particles(world, "minecraft:spit", start, direction, 1.0, 0);
            }
        }
    }
}

fn center(pos: Pos) -> [f64; 3] {
    pos.center()
}

pub(crate) fn remove_taken(world: World<'_>, pos: Pos) -> bool {
    advancements::block_data(world, pos).is_some_and(|data| data.contains_key("Taken"))
        && world.destroy(pos, false)
}

fn tank_stack(id: &str, data: &Compound) -> Option<Vec<u8>> {
    let mut components = compound(data.get("Components"))
        .cloned()
        .unwrap_or_default();
    let custom = components
        .entry(CUSTOM_DATA.into())
        .or_insert_with(|| Value::Compound(Compound::new()));
    if let Value::Compound(fields) = custom {
        write_backtank_air(fields, integer(data.get("Air")));
    }
    fastnbt::to_bytes(&fastnbt::nbt!({
        "id": id,
        "count": 1i32,
        "components": components
    }))
    .ok()
}

fn customize_drop(context: NativeBlockDrop<'_>) -> NativeBlockLootResult {
    if crate::states().and_then(|states| states.kind(context.state)) != Some(Kind::Backtank) {
        return NativeBlockLootResult::Keep;
    }
    let (Some(data), Some(stack)) = (
        context
            .block_entity
            .and_then(|nbt| fastnbt::from_bytes::<Compound>(nbt).ok()),
        fastnbt::from_bytes::<Compound>(context.stack).ok(),
    ) else {
        return NativeBlockLootResult::Keep;
    };
    if data.contains_key("Taken") {
        return NativeBlockLootResult::Discard;
    }
    match stack.get("id") {
        Some(Value::String(id)) if matches!(id.as_str(), COPPER | NETHERITE) => {
            tank_stack(id, &data)
                .map_or(NativeBlockLootResult::Keep, NativeBlockLootResult::Replace)
        }
        _ => NativeBlockLootResult::Keep,
    }
}

pub(crate) fn use_block(context: &UseBlock<'_>, block: &str) -> BlockUseResult {
    let (Some(player), Some(content)) = (context.player, CONTENT.get()) else {
        return BlockUseResult::Pass;
    };
    if context.sneaking
        || !player.may_build()
        || player.player_inventory_stack(CHEST_SLOT).is_some()
    {
        return BlockUseResult::Pass;
    }
    let main_hand = player
        .player_selected_slot()
        .and_then(|slot| player.player_inventory_stack(slot))
        .and_then(|stack| fastnbt::from_bytes::<Compound>(&stack).ok());
    if let Some(Value::String(item)) = main_hand.as_ref().and_then(|stack| stack.get("id"))
        && (item == WRENCH || content.state(item).is_some())
    {
        return BlockUseResult::Pass;
    }
    let world = context.world;
    let pos = context.position;
    let Some(expected) = world.entity_snapshot(pos) else {
        return BlockUseResult::Pass;
    };
    if expected.state != context.state {
        return BlockUseResult::Fail;
    }
    let Ok(mut data) = fastnbt::from_bytes::<Compound>(&expected.nbt) else {
        return BlockUseResult::Pass;
    };
    if data.contains_key("Taken") {
        return BlockUseResult::Fail;
    }
    let (Some(stack), Ok(tx)) = (tank_stack(block, &data), player_transactions::require()) else {
        return BlockUseResult::Fail;
    };
    // Journal the block's consumption together with the equipped item. A crash
    // before removal leaves only a consumed block for the load hook to remove.
    data.insert("Taken".into(), Value::Byte(1));
    let Ok(replacement) = fastnbt::to_bytes(&data) else {
        return BlockUseResult::Fail;
    };
    if !tx.compare_equipped(
        world,
        player,
        &[SlotEdit {
            slot: CHEST_SLOT,
            expected: &[],
            replacement: &stack,
        }],
        Some(BlockEntityEdit {
            position: pos,
            expected: &expected,
            replacement: &replacement,
        }),
    ) {
        return BlockUseResult::Fail;
    }
    world.destroy(pos, false);
    if let Some(effects) = EFFECTS.get() {
        effects.play_sound(
            world,
            center(pos),
            "minecraft:entity.item.pickup",
            SOUND_PLAYERS,
            0.75,
            1.0,
        );
    }
    BlockUseResult::Success
}

#[cfg(test)]
mod native_scalar_stack_tests {
    use super::*;

    #[test]
    fn generated_native_backtank_debit_preserves_whole_stack_and_warning_policy() {
        fn legacy(mut stack: Compound, air: i32, cost: i32, warnings: u8) -> Option<Compound> {
            let Value::Compound(parts) = stack.get_mut("components")? else {
                return None;
            };
            let Value::Compound(data) = parts.get_mut(CUSTOM_DATA)? else {
                return None;
            };
            data.insert(AIR_COMPONENT.into(), Value::Int((air - cost).max(0)));
            if warnings == 0 {
                data.remove(AIR_WARNING);
            } else {
                data.insert(AIR_WARNING.into(), Value::Int(i32::from(warnings)));
            }
            Some(stack)
        }

        let Value::Compound(base) = fastnbt::nbt!({
            "id": "create:copper_backtank", "count": 1i32, "other_root": 31i32,
            "components": {
                "minecraft:damage": 17i32,
                "!minecraft:custom_data": {},
                "minecraft:custom_data": {
                    "create:banktank_air": 50i32, "create:backtank_warning": 9i32,
                    "unrelated": {"marker": 72i32}
                }
            }
        }) else {
            unreachable!()
        };
        let mut malformed_value = base.clone();
        let Some(Value::Compound(parts)) = malformed_value.get_mut("components") else {
            unreachable!()
        };
        let Some(Value::Compound(data)) = parts.get_mut(CUSTOM_DATA) else {
            unreachable!()
        };
        data.insert(AIR_COMPONENT.into(), Value::Long(50));
        let mut missing_custom = base.clone();
        let Some(Value::Compound(parts)) = missing_custom.get_mut("components") else {
            unreachable!()
        };
        parts.remove(CUSTOM_DATA);
        let mut malformed_custom = missing_custom.clone();
        let Some(Value::Compound(parts)) = malformed_custom.get_mut("components") else {
            unreachable!()
        };
        parts.insert(CUSTOM_DATA.into(), Value::Byte(1));
        let mut missing_parts = base.clone();
        missing_parts.remove("components");
        let mut malformed_parts = missing_parts.clone();
        malformed_parts.insert("components".into(), Value::Int(1));

        for stack in [
            base,
            malformed_value,
            missing_custom,
            malformed_custom,
            missing_parts,
            malformed_parts,
        ] {
            for (air, cost, warnings) in [(50, 1, 0), (50, 45, 1), (5, 5, 2), (50, 50, 3)] {
                let before = fastnbt::to_bytes(&stack).unwrap();
                let expected = legacy(stack.clone(), air, cost, warnings);
                let actual = AirSource {
                    slot: 38,
                    air,
                    maximum: 100,
                    before: before.clone(),
                    stack: stack.clone(),
                }
                .spend(cost);
                match (expected, actual) {
                    (Some(expected), Some(paid)) => {
                        assert_eq!(paid.slot, 38);
                        assert_eq!(paid.expected, before);
                        assert_eq!(paid.warnings(), warnings);
                        let after: Compound = fastnbt::from_bytes(&paid.replacement).unwrap();
                        assert_eq!(after, expected);
                    }
                    (None, None) => {}
                    _ => panic!("generated existing-only path changed debit admission"),
                }
            }
        }
    }
}
