//! Color variants of existing Fabric v3.2.1 devices and their recoloring recipes.

use moddedmc_api::{
    content::Content,
    crafting::{Finish, Finished},
    interaction::{BlockUseResult, UseBlock},
    stacks::ItemStacks,
};

use crate::{blocks::Definition, network::Role, settings::Compound, stack::Stack};

pub(crate) struct Variant {
    pub id: &'static str,
    pub base: &'static str,
    pub name: &'static str,
    pub model: &'static str,
    universal: bool,
}

macro_rules! variants {
    ($base:literal, $name:literal, $universal:literal; $($id:literal => $label:literal),+ $(,)?) => {
        &[$(Variant {
            id: concat!("refinedstorage:", $id),
            base: concat!("refinedstorage:", $base),
            name: concat!($label, " ", $name),
            model: concat!("refinedstorage:block/", $id),
            universal: $universal,
        }),+]
    };
}

const FAMILIES: &[&[Variant]] = &[
    variants!("autocrafter", "Autocrafter", true;
        "white_autocrafter" => "White",
        "orange_autocrafter" => "Orange",
        "magenta_autocrafter" => "Magenta",
        "yellow_autocrafter" => "Yellow",
        "lime_autocrafter" => "Lime",
        "pink_autocrafter" => "Pink",
        "gray_autocrafter" => "Gray",
        "light_gray_autocrafter" => "Light Gray",
        "cyan_autocrafter" => "Cyan",
        "purple_autocrafter" => "Purple",
        "blue_autocrafter" => "Blue",
        "brown_autocrafter" => "Brown",
        "green_autocrafter" => "Green",
        "red_autocrafter" => "Red",
        "black_autocrafter" => "Black",
    ),
    variants!("autocrafting_monitor", "Autocrafting Monitor", true;
        "white_autocrafting_monitor" => "White",
        "orange_autocrafting_monitor" => "Orange",
        "magenta_autocrafting_monitor" => "Magenta",
        "yellow_autocrafting_monitor" => "Yellow",
        "lime_autocrafting_monitor" => "Lime",
        "pink_autocrafting_monitor" => "Pink",
        "gray_autocrafting_monitor" => "Gray",
        "light_gray_autocrafting_monitor" => "Light Gray",
        "cyan_autocrafting_monitor" => "Cyan",
        "purple_autocrafting_monitor" => "Purple",
        "blue_autocrafting_monitor" => "Blue",
        "brown_autocrafting_monitor" => "Brown",
        "green_autocrafting_monitor" => "Green",
        "red_autocrafting_monitor" => "Red",
        "black_autocrafting_monitor" => "Black",
    ),
    variants!("cable", "Cable", false;
        "white_cable" => "White",
        "orange_cable" => "Orange",
        "magenta_cable" => "Magenta",
        "light_blue_cable" => "Light Blue",
        "yellow_cable" => "Yellow",
        "lime_cable" => "Lime",
        "pink_cable" => "Pink",
        "light_gray_cable" => "Light Gray",
        "cyan_cable" => "Cyan",
        "purple_cable" => "Purple",
        "blue_cable" => "Blue",
        "brown_cable" => "Brown",
        "green_cable" => "Green",
        "red_cable" => "Red",
        "black_cable" => "Black",
    ),
    variants!("constructor", "Constructor", false;
        "white_constructor" => "White",
        "orange_constructor" => "Orange",
        "magenta_constructor" => "Magenta",
        "light_blue_constructor" => "Light Blue",
        "yellow_constructor" => "Yellow",
        "lime_constructor" => "Lime",
        "pink_constructor" => "Pink",
        "light_gray_constructor" => "Light Gray",
        "cyan_constructor" => "Cyan",
        "purple_constructor" => "Purple",
        "blue_constructor" => "Blue",
        "brown_constructor" => "Brown",
        "green_constructor" => "Green",
        "red_constructor" => "Red",
        "black_constructor" => "Black",
    ),
    variants!("controller", "Controller", true;
        "white_controller" => "White",
        "orange_controller" => "Orange",
        "magenta_controller" => "Magenta",
        "yellow_controller" => "Yellow",
        "lime_controller" => "Lime",
        "pink_controller" => "Pink",
        "gray_controller" => "Gray",
        "light_gray_controller" => "Light Gray",
        "cyan_controller" => "Cyan",
        "purple_controller" => "Purple",
        "blue_controller" => "Blue",
        "brown_controller" => "Brown",
        "green_controller" => "Green",
        "red_controller" => "Red",
        "black_controller" => "Black",
    ),
    variants!("crafting_grid", "Crafting Grid", true;
        "white_crafting_grid" => "White",
        "orange_crafting_grid" => "Orange",
        "magenta_crafting_grid" => "Magenta",
        "yellow_crafting_grid" => "Yellow",
        "lime_crafting_grid" => "Lime",
        "pink_crafting_grid" => "Pink",
        "gray_crafting_grid" => "Gray",
        "light_gray_crafting_grid" => "Light Gray",
        "cyan_crafting_grid" => "Cyan",
        "purple_crafting_grid" => "Purple",
        "blue_crafting_grid" => "Blue",
        "brown_crafting_grid" => "Brown",
        "green_crafting_grid" => "Green",
        "red_crafting_grid" => "Red",
        "black_crafting_grid" => "Black",
    ),
    variants!("creative_controller", "Creative Controller", true;
        "white_creative_controller" => "White",
        "orange_creative_controller" => "Orange",
        "magenta_creative_controller" => "Magenta",
        "yellow_creative_controller" => "Yellow",
        "lime_creative_controller" => "Lime",
        "pink_creative_controller" => "Pink",
        "gray_creative_controller" => "Gray",
        "light_gray_creative_controller" => "Light Gray",
        "cyan_creative_controller" => "Cyan",
        "purple_creative_controller" => "Purple",
        "blue_creative_controller" => "Blue",
        "brown_creative_controller" => "Brown",
        "green_creative_controller" => "Green",
        "red_creative_controller" => "Red",
        "black_creative_controller" => "Black",
    ),
    variants!("destructor", "Destructor", false;
        "white_destructor" => "White",
        "orange_destructor" => "Orange",
        "magenta_destructor" => "Magenta",
        "light_blue_destructor" => "Light Blue",
        "yellow_destructor" => "Yellow",
        "lime_destructor" => "Lime",
        "pink_destructor" => "Pink",
        "light_gray_destructor" => "Light Gray",
        "cyan_destructor" => "Cyan",
        "purple_destructor" => "Purple",
        "blue_destructor" => "Blue",
        "brown_destructor" => "Brown",
        "green_destructor" => "Green",
        "red_destructor" => "Red",
        "black_destructor" => "Black",
    ),
    variants!("detector", "Detector", true;
        "white_detector" => "White",
        "orange_detector" => "Orange",
        "magenta_detector" => "Magenta",
        "yellow_detector" => "Yellow",
        "lime_detector" => "Lime",
        "pink_detector" => "Pink",
        "gray_detector" => "Gray",
        "light_gray_detector" => "Light Gray",
        "cyan_detector" => "Cyan",
        "purple_detector" => "Purple",
        "blue_detector" => "Blue",
        "brown_detector" => "Brown",
        "green_detector" => "Green",
        "red_detector" => "Red",
        "black_detector" => "Black",
    ),
    variants!("disk_interface", "Disk Interface", true;
        "white_disk_interface" => "White",
        "orange_disk_interface" => "Orange",
        "magenta_disk_interface" => "Magenta",
        "yellow_disk_interface" => "Yellow",
        "lime_disk_interface" => "Lime",
        "pink_disk_interface" => "Pink",
        "gray_disk_interface" => "Gray",
        "light_gray_disk_interface" => "Light Gray",
        "cyan_disk_interface" => "Cyan",
        "purple_disk_interface" => "Purple",
        "blue_disk_interface" => "Blue",
        "brown_disk_interface" => "Brown",
        "green_disk_interface" => "Green",
        "red_disk_interface" => "Red",
        "black_disk_interface" => "Black",
    ),
    variants!("exporter", "Exporter", false;
        "white_exporter" => "White",
        "orange_exporter" => "Orange",
        "magenta_exporter" => "Magenta",
        "light_blue_exporter" => "Light Blue",
        "yellow_exporter" => "Yellow",
        "lime_exporter" => "Lime",
        "pink_exporter" => "Pink",
        "light_gray_exporter" => "Light Gray",
        "cyan_exporter" => "Cyan",
        "purple_exporter" => "Purple",
        "blue_exporter" => "Blue",
        "brown_exporter" => "Brown",
        "green_exporter" => "Green",
        "red_exporter" => "Red",
        "black_exporter" => "Black",
    ),
    variants!("external_storage", "External Storage", false;
        "white_external_storage" => "White",
        "orange_external_storage" => "Orange",
        "magenta_external_storage" => "Magenta",
        "light_blue_external_storage" => "Light Blue",
        "yellow_external_storage" => "Yellow",
        "lime_external_storage" => "Lime",
        "pink_external_storage" => "Pink",
        "light_gray_external_storage" => "Light Gray",
        "cyan_external_storage" => "Cyan",
        "purple_external_storage" => "Purple",
        "blue_external_storage" => "Blue",
        "brown_external_storage" => "Brown",
        "green_external_storage" => "Green",
        "red_external_storage" => "Red",
        "black_external_storage" => "Black",
    ),
    variants!("grid", "Grid", true;
        "white_grid" => "White",
        "orange_grid" => "Orange",
        "magenta_grid" => "Magenta",
        "yellow_grid" => "Yellow",
        "lime_grid" => "Lime",
        "pink_grid" => "Pink",
        "gray_grid" => "Gray",
        "light_gray_grid" => "Light Gray",
        "cyan_grid" => "Cyan",
        "purple_grid" => "Purple",
        "blue_grid" => "Blue",
        "brown_grid" => "Brown",
        "green_grid" => "Green",
        "red_grid" => "Red",
        "black_grid" => "Black",
    ),
    variants!("importer", "Importer", false;
        "white_importer" => "White",
        "orange_importer" => "Orange",
        "magenta_importer" => "Magenta",
        "light_blue_importer" => "Light Blue",
        "yellow_importer" => "Yellow",
        "lime_importer" => "Lime",
        "pink_importer" => "Pink",
        "light_gray_importer" => "Light Gray",
        "cyan_importer" => "Cyan",
        "purple_importer" => "Purple",
        "blue_importer" => "Blue",
        "brown_importer" => "Brown",
        "green_importer" => "Green",
        "red_importer" => "Red",
        "black_importer" => "Black",
    ),
    variants!("network_receiver", "Network Receiver", true;
        "white_network_receiver" => "White",
        "orange_network_receiver" => "Orange",
        "magenta_network_receiver" => "Magenta",
        "yellow_network_receiver" => "Yellow",
        "lime_network_receiver" => "Lime",
        "pink_network_receiver" => "Pink",
        "gray_network_receiver" => "Gray",
        "light_gray_network_receiver" => "Light Gray",
        "cyan_network_receiver" => "Cyan",
        "purple_network_receiver" => "Purple",
        "blue_network_receiver" => "Blue",
        "brown_network_receiver" => "Brown",
        "green_network_receiver" => "Green",
        "red_network_receiver" => "Red",
        "black_network_receiver" => "Black",
    ),
    variants!("network_transmitter", "Network Transmitter", true;
        "white_network_transmitter" => "White",
        "orange_network_transmitter" => "Orange",
        "magenta_network_transmitter" => "Magenta",
        "yellow_network_transmitter" => "Yellow",
        "lime_network_transmitter" => "Lime",
        "pink_network_transmitter" => "Pink",
        "gray_network_transmitter" => "Gray",
        "light_gray_network_transmitter" => "Light Gray",
        "cyan_network_transmitter" => "Cyan",
        "purple_network_transmitter" => "Purple",
        "blue_network_transmitter" => "Blue",
        "brown_network_transmitter" => "Brown",
        "green_network_transmitter" => "Green",
        "red_network_transmitter" => "Red",
        "black_network_transmitter" => "Black",
    ),
    variants!("pattern_grid", "Pattern Grid", true;
        "white_pattern_grid" => "White",
        "orange_pattern_grid" => "Orange",
        "magenta_pattern_grid" => "Magenta",
        "yellow_pattern_grid" => "Yellow",
        "lime_pattern_grid" => "Lime",
        "pink_pattern_grid" => "Pink",
        "gray_pattern_grid" => "Gray",
        "light_gray_pattern_grid" => "Light Gray",
        "cyan_pattern_grid" => "Cyan",
        "purple_pattern_grid" => "Purple",
        "blue_pattern_grid" => "Blue",
        "brown_pattern_grid" => "Brown",
        "green_pattern_grid" => "Green",
        "red_pattern_grid" => "Red",
        "black_pattern_grid" => "Black",
    ),
    variants!("security_manager", "Security Manager", true;
        "white_security_manager" => "White",
        "orange_security_manager" => "Orange",
        "magenta_security_manager" => "Magenta",
        "yellow_security_manager" => "Yellow",
        "lime_security_manager" => "Lime",
        "pink_security_manager" => "Pink",
        "gray_security_manager" => "Gray",
        "light_gray_security_manager" => "Light Gray",
        "cyan_security_manager" => "Cyan",
        "purple_security_manager" => "Purple",
        "blue_security_manager" => "Blue",
        "brown_security_manager" => "Brown",
        "green_security_manager" => "Green",
        "red_security_manager" => "Red",
        "black_security_manager" => "Black",
    ),
    variants!("wireless_transmitter", "Wireless Transmitter", false;
        "white_wireless_transmitter" => "White",
        "orange_wireless_transmitter" => "Orange",
        "magenta_wireless_transmitter" => "Magenta",
        "yellow_wireless_transmitter" => "Yellow",
        "lime_wireless_transmitter" => "Lime",
        "pink_wireless_transmitter" => "Pink",
        "gray_wireless_transmitter" => "Gray",
        "light_gray_wireless_transmitter" => "Light Gray",
        "cyan_wireless_transmitter" => "Cyan",
        "purple_wireless_transmitter" => "Purple",
        "blue_wireless_transmitter" => "Blue",
        "brown_wireless_transmitter" => "Brown",
        "green_wireless_transmitter" => "Green",
        "red_wireless_transmitter" => "Red",
        "black_wireless_transmitter" => "Black",
    ),
];

const DYES: [&str; 16] = [
    "white",
    "orange",
    "magenta",
    "light_blue",
    "yellow",
    "lime",
    "pink",
    "gray",
    "light_gray",
    "cyan",
    "purple",
    "blue",
    "brown",
    "green",
    "red",
    "black",
];

impl Variant {
    pub(crate) fn connection_color(&self) -> Option<&'static str> {
        if self.universal { None } else { self.dye() }
    }

    fn dye(&self) -> Option<&'static str> {
        let suffix = self.base.strip_prefix("refinedstorage:")?;
        self.id
            .strip_prefix("refinedstorage:")?
            .strip_suffix(suffix)?
            .strip_suffix('_')
    }
}

pub(crate) fn variants() -> impl Iterator<Item = &'static Variant> {
    FAMILIES.iter().copied().flatten()
}

fn families() -> impl Iterator<Item = &'static str> {
    FAMILIES
        .iter()
        .filter_map(|family| family.first()?.base.strip_prefix("refinedstorage:"))
        .chain(["relay", "autocrafter_manager"])
}

pub(crate) fn base_name(id: &str) -> Option<&str> {
    let name = id.strip_prefix("refinedstorage:")?;
    let bare = DYES.iter().find_map(|dye| {
        let suffix = name.strip_prefix(dye)?.strip_prefix('_')?;
        families().any(|family| family == suffix).then_some(suffix)
    });
    Some(bare.unwrap_or(name))
}

pub(crate) fn has_palette(base: &str) -> bool {
    let Some(base) = base.strip_prefix("refinedstorage:") else {
        return false;
    };
    base == "autocrafter_manager" || families().any(|family| family == base)
}

/// Relay variants are registered separately from the original color families.
pub(crate) fn relay_palette(definition: Definition) -> bool {
    definition.role == Role::Relay
        && crate::release_catalog::configuration_family(definition.id)
            == Some("refinedstorage:relay")
}

/// Opting a Relay into native sneak-use must not make ordinary held items
/// bind, open a device, or stop their former item-use/placement path.
pub(crate) fn relay_sneak_result(
    definition: Definition,
    sneaking: bool,
    with_item: bool,
    main_hand: bool,
    held_count: impl FnOnce() -> u32,
    offhand_nonempty: impl FnOnce() -> bool,
    attempt: impl FnOnce() -> Option<BlockUseResult>,
) -> Option<BlockUseResult> {
    if !sneaking || !with_item || !relay_palette(definition) {
        return None;
    }
    if held_count() > 0 {
        return Some(attempt().unwrap_or(BlockUseResult::Pass));
    }
    // With an empty main hand, an occupied offhand made vanilla skip the
    // block callback before Relay opt-in. Do not open a menu on that packet.
    (main_hand && offhand_nonempty()).then_some(BlockUseResult::Pass)
}

fn recolor_target(definition: Definition, color: &str) -> Option<&'static str> {
    if !DYES.contains(&color) {
        return None;
    }
    let base = definition.base();
    let destination = match definition.role {
        Role::AutocrafterManager => crate::release_catalog::manager_color(color)?,
        Role::Relay if relay_palette(definition) => crate::release_catalog::relay_color(color)?,
        Role::Relay => return None,
        _ => variants()
            .find(|variant| variant.base == base && variant.dye() == Some(color))
            .map_or(base, |variant| variant.id),
    };
    (destination != definition.id).then_some(destination)
}

pub(crate) fn recolor(
    content: Content,
    stacks: ItemStacks,
    definition: Definition,
    event: &UseBlock<'_>,
) -> Option<BlockUseResult> {
    let hand = event.stack.read()?;
    let component = stacks.component(&hand, "minecraft:dye")?;
    let component: Compound = fastnbt::from_bytes(&component).ok()?;
    let fastnbt::Value::String(color) = component.get("value")? else {
        return None;
    };
    let destination = recolor_target(definition, color)?;
    let descriptor = content.describe_state(event.state)?;
    let (_, properties) = descriptor.split_once('[')?;
    let state = content.state(&format!("{destination}[{properties}"))?;
    let before = event.world.entity_snapshot(event.position)?;
    if before.state != event.state {
        return Some(BlockUseResult::Fail);
    }
    let mut entity: Compound = fastnbt::from_bytes(&before.nbt).ok()?;
    entity.insert("id".into(), fastnbt::Value::String(destination.into()));
    let entity = fastnbt::to_bytes(&entity).ok()?;
    let applied = if event.creative {
        event
            .world
            .compare_replace_entity(event.position, &before, state, Some(&entity))
    } else {
        let item = Stack::parse(&hand)?;
        let remaining = if item.count == 1 {
            Vec::new()
        } else {
            item.with_count(item.count - 1)?
        };
        event.compare_hand_block_state(&hand, &remaining, &before, state, &entity)
    };
    Some(if applied {
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    })
}

pub(crate) fn finish(recipe: &Finish<'_>) -> Option<Finished> {
    let rule = crate::release_finishers::FINISHERS.get(recipe.recipe)?;
    if rule.kind != moddedmc_api::crafting::FinisherKind::Recolor {
        return crate::upgrade::finish(recipe, rule);
    }
    let mut result = Stack::parse(recipe.result)?;
    if result.id != rule.output {
        return None;
    }
    let tags = moddedmc_api::tags::require().ok()?;
    let source = recipe.grid.iter().find_map(|bytes| {
        let stack = Stack::parse(bytes)?;
        rule.accepts(&stack.id, |tag, id| tags.contains("item", tag, id))
            .then_some(stack)
    })?;
    if let Some(fastnbt::Value::Compound(components)) = source.key.get("components")
        && let Some(placed_data) = components.get("minecraft:block_entity_data")
    {
        result.key.insert(
            "components".into(),
            fastnbt::Value::Compound(Compound::from([(
                "minecraft:block_entity_data".into(),
                placed_data.clone(),
            )])),
        );
    }
    Some(Finished {
        result: result.with_count(1)?,
        remainders: Vec::new(),
    })
}

#[cfg(test)]
mod recolor_tests {
    use super::*;

    #[test]
    fn relay_sneak_held_dispatch_keeps_item_fallthrough_and_exact_recolor_outcomes() {
        let relay = Definition::new("refinedstorage:red_relay", "Relay", Role::Relay, "");
        for main_hand in [false, true] {
            for outcome in [
                None,
                Some(BlockUseResult::Success),
                Some(BlockUseResult::Fail),
            ] {
                assert_eq!(
                    relay_sneak_result(
                        relay,
                        true,
                        true,
                        main_hand,
                        || 1,
                        || panic!("occupied clicked hand needs no opposite-hand query"),
                        || outcome,
                    ),
                    Some(outcome.unwrap_or(BlockUseResult::Pass))
                );
            }
        }

        assert_eq!(
            relay_sneak_result(
                relay,
                true,
                true,
                true,
                || 0,
                || true,
                || panic!("empty clicked hand cannot recolor"),
            ),
            Some(BlockUseResult::Pass)
        );
        assert_eq!(
            relay_sneak_result(
                relay,
                true,
                true,
                true,
                || 0,
                || false,
                || panic!("both empty hands keep the previous block path"),
            ),
            None
        );
        assert_eq!(
            relay_sneak_result(
                relay,
                true,
                true,
                false,
                || 0,
                || panic!("empty offhand already uses the old offhand pass"),
                || panic!("empty clicked hand cannot recolor"),
            ),
            None
        );
    }

    #[test]
    fn relay_sneak_dispatch_ignores_ordinary_empty_use_and_other_families() {
        let relay = Definition::new("refinedstorage:relay", "Relay", Role::Relay, "");
        let grid = Definition::new("refinedstorage:grid", "Grid", Role::Grid, "");
        let guessed = Definition::new("refinedstorage:fake_relay", "Relay", Role::Relay, "");
        for (definition, sneaking, with_item) in [
            (relay, false, true),
            (relay, true, false),
            (grid, true, true),
            (guessed, true, true),
        ] {
            assert_eq!(
                relay_sneak_result(
                    definition,
                    sneaking,
                    with_item,
                    true,
                    || panic!("not an admitted Relay held-use route"),
                    || panic!("not an admitted Relay held-use route"),
                    || panic!("not an admitted Relay held-use route"),
                ),
                None
            );
        }
    }

    #[test]
    fn relay_recolor_targets_every_exact_registered_color_and_no_op() {
        let colors = [
            ("white", "refinedstorage:white_relay"),
            ("orange", "refinedstorage:orange_relay"),
            ("magenta", "refinedstorage:magenta_relay"),
            ("light_blue", "refinedstorage:relay"),
            ("yellow", "refinedstorage:yellow_relay"),
            ("lime", "refinedstorage:lime_relay"),
            ("pink", "refinedstorage:pink_relay"),
            ("gray", "refinedstorage:gray_relay"),
            ("light_gray", "refinedstorage:light_gray_relay"),
            ("cyan", "refinedstorage:cyan_relay"),
            ("purple", "refinedstorage:purple_relay"),
            ("blue", "refinedstorage:blue_relay"),
            ("brown", "refinedstorage:brown_relay"),
            ("green", "refinedstorage:green_relay"),
            ("red", "refinedstorage:red_relay"),
            ("black", "refinedstorage:black_relay"),
        ];
        for (current_color, current_id) in colors {
            let definition = Definition::new(current_id, "Relay", Role::Relay, "");
            assert!(relay_palette(definition));
            assert_eq!(recolor_target(definition, current_color), None);
            for (target_color, target_id) in colors {
                assert_eq!(
                    recolor_target(definition, target_color),
                    (current_id != target_id).then_some(target_id)
                );
            }
            assert_eq!(recolor_target(definition, "not_a_dye"), None);
        }
    }

    #[test]
    fn relay_palette_does_not_admit_guessed_ids_or_change_other_families() {
        for id in [
            "refinedstorage:light_blue_relay",
            "refinedstorage:fake_relay",
            "other:blue_relay",
        ] {
            let definition = Definition::new(id, "Relay", Role::Relay, "");
            assert!(!relay_palette(definition));
            assert_eq!(recolor_target(definition, "white"), None);
        }
        let wrong_role = Definition::new("refinedstorage:red_relay", "Relay", Role::Grid, "");
        assert!(!relay_palette(wrong_role));
        let manager = Definition::new(
            "refinedstorage:autocrafter_manager",
            "Manager",
            Role::AutocrafterManager,
            "",
        );
        assert!(!relay_palette(manager));
        assert_eq!(
            recolor_target(manager, "red"),
            Some("refinedstorage:red_autocrafter_manager")
        );
        assert_eq!(recolor_target(manager, "light_blue"), None);
        let grid = crate::blocks::definitions()
            .find(|definition| definition.id == "refinedstorage:blue_grid")
            .unwrap();
        assert!(!relay_palette(grid));
        assert!(has_palette(grid.base()));
        assert_eq!(
            recolor_target(grid, "light_blue"),
            Some("refinedstorage:grid")
        );
        assert_eq!(recolor_target(grid, "blue"), None);
        assert_eq!(recolor_target(grid, "not_a_dye"), None);
    }
}
