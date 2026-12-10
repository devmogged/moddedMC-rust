use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{EntitySnapshot, World},
    crafting::{self, Finish, Finished},
    interaction::{
        BlockAttackStart, BlockUseResult, Interaction, InteractionExtension, PlayerBlockAction,
        PlayerBlockPermission, UseBlock,
    },
    items::{self, Item},
    resources,
};

use crate::{
    API,
    blocks::{Family, STORAGE, Storage, storage},
    double_chests::Container,
    inventory::{Compound, Inventory},
};

const TAPE: &[(&str, &str, i32)] = &[
    ("sophisticatedstorage:packing_tape", "Packing Tape", 8),
    (
        "sophisticatedstorage:super_packing_tape",
        "Super Packing Tape",
        32,
    ),
];
pub(crate) const PACKED: &str = "packed";
const AVERAGE_DROP_SIZE: u32 = 20;
const PORTABLE_PAYLOAD: &str = "pumpkin:portable_block_entity";
const CARRIER: &str = "minecraft:paper";
pub(crate) const PACKED_MODEL: &str = "sophisticatedstorage:packed_storage";

pub(crate) fn require(interaction: Interaction) -> Result<(), InterfaceUnavailable> {
    interaction.require_extension(InteractionExtension::HandBlockTransaction)?;
    interaction.require_extension(InteractionExtension::PlayerBlockPermission)?;
    items::require_defaults()?;
    if crate::general_config::drop_packed() {
        resources::require()?.require_pack_resource_filter()?;
    }
    crafting::require()?.require_packaged_finishers()
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let defaults = items::require_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    for &(id, display_name, durability) in TAPE {
        let mut components = Compound::from([
            ("minecraft:max_stack_size".into(), Value::Int(1)),
            ("minecraft:max_damage".into(), Value::Int(durability)),
            ("minecraft:damage".into(), Value::Int(0)),
        ]);
        if durability == 32 {
            components.insert(
                "minecraft:enchantment_glint_override".into(),
                Value::Byte(1),
            );
        }
        let defaults_nbt = fastnbt::to_bytes(&Compound::from([
            ("id".into(), Value::String(CARRIER.into())),
            ("components".into(), Value::Compound(components)),
        ]))
        .map_err(|_| RegistrationError::InvalidDefinition)?;
        defaults.add_item(
            reg,
            &Item {
                id,
                display_name,
                carrier: CARRIER,
                model: "minecraft:item/lead",
            },
            &defaults_nbt,
        )?;
    }
    let chest_conversions = STORAGE
        .iter()
        .filter(|storage| storage.family == Family::Shulker)
        .map(|storage| format!("{}_from_chest", storage.id))
        .collect::<Vec<_>>();
    let vanilla_conversions = crate::shulkers::COLORS
        .iter()
        .map(|color| {
            format!(
                "sophisticatedstorage:{color}{}",
                crate::shulkers::CONVERSION_SUFFIX
            )
        })
        .collect::<Vec<_>>();
    let wood_recipes = crate::wood::recipes().collect::<Vec<_>>();
    let flat_recipes = STORAGE
        .iter()
        .filter(|storage| storage.family == Family::Barrel)
        .filter_map(|storage| storage.id.strip_prefix("sophisticatedstorage:"))
        .map(|name| format!("{}{name}", crate::wood::FLAT_RECIPE_PREFIX))
        .collect::<Vec<_>>();
    let recipes = STORAGE
        .iter()
        .map(|storage| storage.id)
        .filter(|id| {
            !matches!(
                *id,
                "sophisticatedstorage:chest"
                    | "sophisticatedstorage:barrel"
                    | "sophisticatedstorage:shulker_box"
            ) && !id.starts_with("sophisticatedstorage:limited_barrel_")
        })
        .chain(chest_conversions.iter().map(String::as_str))
        .chain(vanilla_conversions.iter().map(String::as_str))
        .chain(wood_recipes.iter().map(String::as_str))
        .chain(flat_recipes.iter().map(String::as_str))
        .chain([
            "sophisticatedstorage:iron_barrel_from_copper_barrel",
            "sophisticatedstorage:iron_chest_from_copper_chest",
            "sophisticatedstorage:iron_shulker_box_from_copper_shulker_box",
            "sophisticatedstorage:iron_tank_from_copper_tank",
            crate::filters::ADVANCED_FILTER,
            crate::compacting::ADVANCED,
        ])
        .collect::<Vec<_>>();
    let limited_iron_conversions = [1, 2, 3, 4].map(|size| {
        format!("sophisticatedstorage:limited_iron_barrel_{size}_from_limited_copper_barrel_{size}")
    });
    let mut recipes = recipes
        .into_iter()
        .chain(limited_iron_conversions.iter().map(String::as_str))
        .collect::<Vec<_>>();
    for id in crate::tanks::ids().filter(|id| !id.ends_with(":tank")) {
        recipes.push(id);
    }
    for id in crate::release_catalog::upgrade_recipes() {
        recipes.push(id);
    }
    recipes.extend_from_slice(crate::group_packing::DOUBLE_RECIPES);
    if crate::general_config::drop_packed() {
        let resources = resources::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        for &(id, _, _) in TAPE {
            let name = id
                .strip_prefix("sophisticatedstorage:")
                .ok_or(RegistrationError::InvalidDefinition)?;
            resources
                .disable_pack_resource(reg, &format!("sophisticatedstorage:recipe/{name}.json"))?;
        }
    }
    crafting::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .finish_packaged_recipes(reg, &recipes, finish_conversion)
}

pub(crate) fn is_packed(entity: &Compound) -> bool {
    matches!(entity.get(PACKED), Some(Value::Byte(value)) if *value != 0)
}

pub(crate) fn allow_break(event: &PlayerBlockPermission<'_>) -> bool {
    event.action != PlayerBlockAction::Destroy
        || event.sneaking
        || excessive_drops(event.world, event.position, event.state).is_none()
}

pub(crate) fn warn_on_attack(event: &BlockAttackStart<'_>) {
    if !event.sneaking
        && let Some((name, count)) = excessive_drops(event.world, event.position, event.state)
        && let Some(player) = event.player.as_player()
    {
        player.send_message(&format!(
            "Breaking {name} would drop about {count} item stacks. Use Packing Tape or sneak while mining."
        ));
    }
}

fn excessive_drops(world: World<'_>, pos: Pos, state: u32) -> Option<(&'static str, u64)> {
    if crate::general_config::drop_packed() {
        return None;
    }
    let api = API.get()?;
    let storage = storage(state)?;
    if storage.family == Family::Shulker {
        return None;
    }
    let container = Container::load(world, pos)?;
    if container.state_at(pos) != Some(state) {
        return None;
    }
    let inventory = container.inventory()?;
    // The release counts both halves from the main chest and only the second half from its partner.
    let first = if container.position == pos {
        0
    } else {
        container.primary_slots()
    };
    let estimated = (first..container.slots())
        .filter_map(|slot| inventory.preview(slot))
        .filter_map(|(count, stack)| {
            let limit = api.stacks.info(&stack)?.max_count.min(AVERAGE_DROP_SIZE);
            (limit != 0).then(|| u64::from(count.div_ceil(limit)))
        })
        .sum::<u64>();
    (estimated > crate::general_config::get().too_many_item_entity_drops)
        .then_some((storage.name, estimated))
}

pub(crate) fn is_packed_bytes(bytes: &[u8]) -> bool {
    fastnbt::from_bytes::<Compound>(bytes)
        .ok()
        .is_some_and(|entity| is_packed(&entity))
}

pub(crate) fn unpack(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut entity: Compound = fastnbt::from_bytes(bytes).ok()?;
    entity.remove(PACKED);
    fastnbt::to_bytes(&entity).ok()
}

pub(crate) fn wrap_item(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut item: Compound = fastnbt::from_bytes(bytes).ok()?;
    let Value::Compound(components) = item
        .entry("components".into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    else {
        return None;
    };
    components.insert(
        "minecraft:item_model".into(),
        Value::String(PACKED_MODEL.into()),
    );
    fastnbt::to_bytes(&item).ok()
}

pub(crate) fn pack(
    event: &UseBlock<'_>,
    storage: &Storage,
    snapshot: &EntitySnapshot,
) -> Option<BlockUseResult> {
    if storage.family == Family::Shulker {
        return None;
    }
    if let Some(result) = disabled_wood_tape(event) {
        return Some(result);
    }
    let result = seal(event, snapshot, || {
        if Inventory::read_storage(&snapshot.nbt, storage).is_none() {
            return false;
        }
        if crate::shulkers::portable(storage, &snapshot.nbt, snapshot.state).is_none() {
            event.action_bar("This storage contains too much item data to pack.");
            return false;
        }
        true
    })?;
    if result == BlockUseResult::Success {
        crate::tape_visual::refresh(event.world, event.position);
        if storage.is_limited() {
            crate::limited_visual::changed(event.world, event.position);
        }
    }
    Some(result)
}

pub(crate) fn disabled_wood_tape(event: &UseBlock<'_>) -> Option<BlockUseResult> {
    if !crate::general_config::drop_packed() || !event.with_item {
        return None;
    }
    let hand = event.stack.read()?;
    let stack = crate::inventory::decode_stack(&hand)?;
    let id = crate::filters::item_id(&stack)?;
    TAPE.iter().any(|(tape, _, _)| *tape == id).then(|| {
        event.action_bar("Packing Tape is disabled when automatic packed drops are enabled.");
        BlockUseResult::Fail
    })
}

pub(crate) fn seal(
    event: &UseBlock<'_>,
    snapshot: &EntitySnapshot,
    can_pack: impl FnOnce() -> bool,
) -> Option<BlockUseResult> {
    if !event.with_item {
        return None;
    }
    let hand = event.stack.read()?;
    let stack: Compound = fastnbt::from_bytes(&hand).ok()?;
    let Value::String(item) = stack.get("id")? else {
        return None;
    };
    let &(_, _, durability) = TAPE.iter().find(|(id, _, _)| item == id)?;
    let success = || {
        let mut entity: Compound = fastnbt::from_bytes(&snapshot.nbt).ok()?;
        if is_packed(&entity) || snapshot.state != event.state || !can_pack() {
            return None;
        }
        entity.insert(PACKED.into(), Value::Byte(1));
        let saved = fastnbt::to_bytes(&entity).ok()?;
        if event.creative {
            return Some(event.world.compare_entity(event.position, snapshot, &saved));
        }
        let next = wear_tape(stack, durability, false)?;
        Some(event.compare_hand_block(&hand, &next, snapshot, &saved))
    };
    Some(if success() == Some(true) {
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    })
}

pub(crate) fn tape_remainder(bytes: &[u8], double_chest: bool) -> Option<Vec<u8>> {
    let stack: Compound = fastnbt::from_bytes(bytes).ok()?;
    let Value::String(id) = stack.get("id")? else {
        return None;
    };
    let &(_, _, durability) = TAPE.iter().find(|(item, _, _)| id == item)?;
    wear_tape(stack, durability, double_chest)
}

fn wear_tape(mut stack: Compound, durability: i32, double_chest: bool) -> Option<Vec<u8>> {
    let Value::Compound(components) = stack
        .entry("components".into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    else {
        return None;
    };
    let limit = match components.get("minecraft:max_damage") {
        Some(Value::Int(limit)) => *limit,
        _ => durability,
    };
    let damage = match components.get("minecraft:damage") {
        Some(Value::Int(damage)) => damage.saturating_add(1),
        _ => 1,
    };
    if damage >= limit {
        return Some(Vec::new());
    }
    // ChestBlock.packStorage invokes the wooden packing routine twice on
    // the same held stack, but returns the first half's transformation.
    // A second-half exhaustion therefore leaves a fully worn tape until
    // its next successful use. A tank column invokes its packing routine once.
    let damage = if double_chest {
        damage.saturating_add(1).min(limit)
    } else {
        damage
    };
    components.insert("minecraft:damage".into(), Value::Int(damage));
    fastnbt::to_bytes(&stack).ok()
}

fn finish_conversion(recipe: &Finish<'_>) -> Option<Finished> {
    if recipe
        .grid
        .iter()
        .any(|stack| crate::group_packing::has_payload(stack))
    {
        return crate::group_packing::finish_upgrade(recipe);
    }
    if crate::group_packing::DOUBLE_RECIPES.contains(&recipe.recipe) {
        return None;
    }
    if matches!(
        recipe.recipe,
        crate::filters::ADVANCED_FILTER | crate::compacting::ADVANCED
    ) {
        return crate::filters::advanced_recipe(recipe);
    }
    if let Some(upgrade) = crate::release_catalog::finish_upgrade(recipe) {
        return Some(upgrade);
    }
    if recipe.recipe.starts_with(crate::wood::FLAT_RECIPE_PREFIX) {
        return crate::wood::toggle_flat_top(recipe);
    }
    if let Some(color) = crate::shulkers::conversion_color(recipe.recipe) {
        return Some(Finished {
            result: crate::shulkers::convert_vanilla(recipe, color)?,
            remainders: Vec::new(),
        });
    }
    if let Some(wood) = crate::wood::recipe_wood(recipe) {
        return crate::wood::finish(recipe, wood);
    }
    let mut result: Compound = fastnbt::from_bytes(recipe.result).ok()?;
    let Value::String(id) = result.get("id")? else {
        return None;
    };
    let tank = crate::tanks::is_id(id);
    let destination = STORAGE.iter().find(|storage| storage.id == id);
    if !tank && destination.is_none() {
        return None;
    }
    let shulker = destination.is_some_and(|storage| storage.family == Family::Shulker);
    let mut source = recipe.grid.iter().find_map(|stack| {
        let stack: Compound = fastnbt::from_bytes(stack).ok()?;
        let Value::String(id) = stack.get("id")? else {
            return None;
        };
        let accepts = if tank {
            crate::tanks::is_id(id)
        } else {
            STORAGE.iter().any(|storage| storage.id == id)
        };
        accepts.then_some(stack)
    })?;
    if let Some(Value::Compound(mut components)) = source.remove("components") {
        if let Some(Value::Compound(data)) = components.get_mut("minecraft:custom_data")
            && let Some(Value::Compound(entity)) = data.get_mut(PORTABLE_PAYLOAD)
        {
            if entity.get("id") != source.get("id") {
                return None;
            }
            if let Some(target) = destination {
                let source_id = crate::filters::item_id(entity)?;
                let source_storage = STORAGE.iter().find(|storage| storage.id == source_id)?;
                if source_storage.id != target.id {
                    crate::upgrade_slots::retier(source_storage, target, entity)?;
                    crate::upgrade_slots::retier_inventory(target, entity)?;
                }
            } else if tank {
                *entity = crate::tanks::retier_portable(entity, id)?;
            }
            entity.insert("id".into(), Value::String(id.clone()));
            if shulker
                && components.get("minecraft:item_model")
                    == Some(&Value::String(PACKED_MODEL.into()))
            {
                components.remove("minecraft:item_model");
            }
        }
        if shulker {
            crate::wood::remove_from_item(&mut components);
        }
        result.insert("components".into(), Value::Compound(components));
    }
    let result = fastnbt::to_bytes(&result).ok()?;
    (result.len() <= moddedmc_api::stacks::MAX_STACK_BYTES).then_some(Finished {
        result,
        remainders: Vec::new(),
    })
}

#[cfg(test)]
mod tape_tests {
    use super::*;

    #[test]
    fn double_chests_wear_both_halves_and_keep_the_first_exhaustion_decision() {
        for &(id, _, max) in TAPE {
            let remainder = |damage, paired| {
                let stack = Compound::from([
                    ("id".into(), Value::String(id.into())),
                    ("count".into(), Value::Int(1)),
                    (
                        "components".into(),
                        Value::Compound(Compound::from([
                            ("minecraft:damage".into(), Value::Int(damage)),
                            ("minecraft:max_damage".into(), Value::Int(max)),
                            (
                                "minecraft:custom_data".into(),
                                Value::Compound(Compound::from([("probe".into(), Value::Int(7))])),
                            ),
                        ])),
                    ),
                ]);
                let bytes = fastnbt::to_bytes(&stack).unwrap();
                let result = tape_remainder(&bytes, paired).unwrap();
                if result.is_empty() {
                    return None;
                }
                let result: Compound = fastnbt::from_bytes(&result).unwrap();
                let components = crate::filters::compound(&result, "components").unwrap();
                assert_eq!(
                    crate::filters::compound(components, "minecraft:custom_data")
                        .unwrap()
                        .get("probe"),
                    Some(&Value::Int(7))
                );
                components.get("minecraft:damage").cloned()
            };
            assert_eq!(remainder(0, false), Some(Value::Int(1)));
            assert_eq!(remainder(0, true), Some(Value::Int(2)));
            assert_eq!(remainder(max - 2, true), Some(Value::Int(max)));
            assert_eq!(remainder(max - 1, true), None);
            assert_eq!(remainder(max, false), None);
            assert_eq!(remainder(max - 1, false), None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn carried_tank_upgrade(slot: i8, saved_slots: i8) -> Option<Compound> {
        let source = "sophisticatedstorage:copper_tank";
        let target = "sophisticatedstorage:iron_tank";
        let upgrade = Value::Compound(Compound::from([
            (
                "id".into(),
                Value::String("sophisticatedstorage:xp_pump_upgrade".into()),
            ),
            ("count".into(), Value::Int(1)),
            ("Slot".into(), Value::Byte(slot)),
        ]));
        let entity = Compound::from([
            ("id".into(), Value::String(source.into())),
            ("tankUpgradeSlots".into(), Value::Byte(saved_slots)),
            ("UpgradeItems".into(), Value::List(vec![upgrade])),
            ("showTier".into(), Value::Byte(0)),
            (
                "tankFluid".into(),
                Value::Compound(Compound::from([
                    ("id".into(), Value::String("minecraft:water".into())),
                    ("amount".into(), Value::Int(9_250)),
                ])),
            ),
        ]);
        let mut item = Compound::from([
            ("id".into(), Value::String(source.into())),
            ("count".into(), Value::Int(1)),
        ]);
        crate::links::tool_data(&mut item)?
            .insert(PORTABLE_PAYLOAD.into(), Value::Compound(entity));
        let source_bytes = fastnbt::to_bytes(&item).ok()?;
        let target_bytes = fastnbt::to_bytes(&Compound::from([
            ("id".into(), Value::String(target.into())),
            ("count".into(), Value::Int(1)),
        ]))
        .ok()?;
        let result = finish_conversion(&Finish {
            recipe: "sophisticatedstorage:iron_tank_from_copper_tank",
            grid: vec![&source_bytes],
            result: &target_bytes,
        })?;
        let result: Compound = fastnbt::from_bytes(&result.result).ok()?;
        let data = crate::filters::compound(
            crate::filters::compound(&result, "components")?,
            "minecraft:custom_data",
        )?;
        crate::filters::compound(data, PORTABLE_PAYLOAD).cloned()
    }

    #[test]
    fn carried_single_tank_uses_target_slots_without_losing_contents() {
        for saved in [1, 3] {
            let entity = carried_tank_upgrade(0, saved).expect("craft occupied tank");
            assert_eq!(
                crate::filters::item_id(&entity),
                Some("sophisticatedstorage:iron_tank")
            );
            assert_eq!(entity.get("tankUpgradeSlots"), Some(&Value::Byte(2)));
            assert_eq!(entity.get("showTier"), Some(&Value::Byte(0)));
            assert_eq!(
                crate::filters::compound(&entity, "tankFluid")
                    .unwrap()
                    .get("amount"),
                Some(&Value::Int(9_250))
            );
            assert_eq!(crate::stack_upgrades::installed(&entity).len(), 1);
        }
    }

    #[test]
    fn carried_single_tank_refuses_unrepresentable_upgrade_slot() {
        assert!(carried_tank_upgrade(2, 3).is_none());
    }
}
