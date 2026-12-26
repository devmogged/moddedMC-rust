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

use crate::release_tool_properties as released;

const TAPE: &[(&str, &str, i32, bool)] = &[
    (
        "sophisticatedstorage:packing_tape",
        "Packing Tape",
        released::PACKING_TAPE as i32,
        released::PACKING_TAPE_FOIL,
    ),
    (
        "sophisticatedstorage:super_packing_tape",
        "Super Packing Tape",
        released::SUPER_PACKING_TAPE as i32,
        released::SUPER_PACKING_TAPE_FOIL,
    ),
];
pub(crate) const PACKED: &str = "packed";
const AVERAGE_DROP_SIZE: u32 = 20;
const PORTABLE_PAYLOAD: &str = "pumpkin:portable_block_entity";
const CARRIER: &str = "minecraft:paper";
pub(crate) const PACKED_MODEL: &str = "sophisticatedstorage:packed_storage";

// The .2257 ShulkerBoxFromChestRecipe assets use shulker_from_chest and
// <tier>_shulker_from_<tier>_chest. Retain the packed recipe book's older IDs
// but attach each original destination condition to its actual resource.
pub(crate) const CHEST_CONVERSIONS: &[(&str, &[&str])] = &[
    (
        "sophisticatedstorage:shulker_box",
        &["shulker_box_from_chest"],
    ),
    (
        "sophisticatedstorage:copper_shulker_box",
        &["copper_shulker_box_from_chest"],
    ),
    (
        "sophisticatedstorage:iron_shulker_box",
        &["iron_shulker_box_from_chest"],
    ),
    (
        "sophisticatedstorage:gold_shulker_box",
        &["gold_shulker_box_from_chest"],
    ),
    (
        "sophisticatedstorage:diamond_shulker_box",
        &["diamond_shulker_box_from_chest"],
    ),
    (
        "sophisticatedstorage:netherite_shulker_box",
        &["netherite_shulker_box_from_chest"],
    ),
];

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
    for &(id, display_name, durability, foil) in TAPE {
        let mut components = Compound::from([
            ("minecraft:max_stack_size".into(), Value::Int(1)),
            ("minecraft:max_damage".into(), Value::Int(durability)),
            ("minecraft:damage".into(), Value::Int(0)),
        ]);
        if foil {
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
    let chest_conversions = CHEST_CONVERSIONS
        .iter()
        .flat_map(|(_, recipes)| *recipes)
        .map(|name| format!("sophisticatedstorage:{name}"))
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
        for &(id, _, _, _) in TAPE {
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

/// Packing a Chest is a physical action on its real cells, not a click in the
/// virtual Compression menu. Refuse unknown pairs and invalid saved layouts
/// before spending tape on either half.
pub(crate) fn pack_chest(
    event: &UseBlock<'_>,
    storage: &Storage,
    clicked: &EntitySnapshot,
) -> Option<BlockUseResult> {
    if storage.family != Family::Chest || !event.with_item || !event.main_hand {
        return None;
    }
    let held = crate::inventory::decode_stack(&event.stack.read()?)?;
    let id = crate::filters::item_id(&held)?;
    if !TAPE.iter().any(|(tape, _, _, _)| *tape == id) {
        return None;
    }
    let permitted = event.player.is_some_and(|actor| {
        actor.may_build()
            && actor
                .as_player()
                .is_some_and(|p| crate::within_storage_reach(&p, event.position))
    });
    let result = || {
        if !permitted || clicked.state != event.state {
            return None;
        }
        let container = Container::from_snapshot(event.world, event.position, clicked.clone())?;
        let double = crate::double_chests::is_double(clicked.state);
        if double != container.other.is_some() || container.shared_bank().is_some() {
            return None;
        }
        if crate::compression::blocks_fallback(container.data())
            && !crate::compression::admits_transfer(&container, &container.inventory()?)
        {
            return None;
        }
        if double {
            crate::group_packing::seal(event, clicked)
        } else {
            let result = pack(event, storage, clicked)?;
            crate::upgrade_visual::refresh(event.world, event.position);
            Some(result)
        }
    };
    Some(result().unwrap_or(BlockUseResult::Fail))
}

pub(crate) fn disabled_wood_tape(event: &UseBlock<'_>) -> Option<BlockUseResult> {
    if !crate::general_config::drop_packed() || !event.with_item {
        return None;
    }
    let hand = event.stack.read()?;
    let stack = crate::inventory::decode_stack(&hand)?;
    let id = crate::filters::item_id(&stack)?;
    TAPE.iter().any(|(tape, _, _, _)| *tape == id).then(|| {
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
    let &(_, _, durability, _) = TAPE.iter().find(|(id, _, _, _)| item == id)?;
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
    let &(_, _, durability, _) = TAPE.iter().find(|(item, _, _, _)| id == item)?;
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
