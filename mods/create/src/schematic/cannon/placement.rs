//! Paid structure placement state and the released second pass for attachments.
use super::super::template::PaletteBlock;

pub(super) fn deferred(block: &PaletteBlock, brittle: impl FnOnce(&str) -> bool) -> bool {
    let id = block.id.as_str();
    if matches!(id, "create:gantry_carriage" | "create:mechanical_arm")
        || block.properties.contains_key("hanging")
    {
        return true;
    }
    // The original Cart Assembler explicitly opts out of BaseRailBlock deferral.
    if id == "create:cart_assembler" {
        return false;
    }
    if block.properties.contains_key("face")
        && !matches!(
            id,
            "minecraft:grindstone" | "create:stock_link" | "create:packager_link"
        )
    {
        return true;
    }
    if matches!(
        id,
        "minecraft:ladder"
            | "minecraft:rail"
            | "minecraft:powered_rail"
            | "minecraft:detector_rail"
            | "minecraft:activator_rail"
            | "minecraft:repeater"
            | "minecraft:comparator"
            | "minecraft:redstone_wire"
            | "create:controller_rail"
            | "create:steam_whistle"
            | "create:steam_whistle_extension"
            | "create:andesite_belt_funnel"
            | "create:brass_belt_funnel"
    ) || id.strip_prefix("minecraft:").is_some_and(|name| {
        name == "torch"
            || name.ends_with("_torch")
            || name.ends_with("_sign")
            || name.ends_with("_pressure_plate")
            || name.ends_with("_carpet")
    }) {
        return true;
    }
    brittle(id)
}

pub(super) fn plain_lower_half(block: &PaletteBlock) -> bool {
    block
        .properties
        .get("half")
        .is_some_and(|half| half == "lower")
        && block.id.strip_prefix("minecraft:").is_some_and(|id| {
            id.ends_with("_door")
                || matches!(
                    id,
                    "sunflower" | "lilac" | "rose_bush" | "peony" | "tall_grass" | "large_fern"
                )
        })
}

pub(super) fn normalize(block: &PaletteBlock) -> PaletteBlock {
    let mut placed = block.clone();
    for (property, new) in [
        ("age", "0"),
        ("extended", "false"),
        ("waterlogged", "false"),
    ] {
        if let Some(value) = placed.properties.get_mut(property) {
            *value = new.into();
        }
    }
    match block.id.as_str() {
        "minecraft:composter" => {
            placed.properties.insert("level".into(), "0".into());
        }
        "minecraft:water_cauldron"
        | "minecraft:lava_cauldron"
        | "minecraft:powder_snow_cauldron" => {
            placed.id = "minecraft:cauldron".into();
            placed.properties.clear();
        }
        _ => (),
    }
    placed
}

pub(super) fn item_alias(id: &str) -> Option<&'static str> {
    match id {
        "minecraft:wall_torch" => Some("minecraft:torch"),
        "minecraft:soul_wall_torch" => Some("minecraft:soul_torch"),
        "minecraft:redstone_wall_torch" => Some("minecraft:redstone_torch"),
        "minecraft:tall_grass" => Some("minecraft:short_grass"),
        "minecraft:large_fern" => Some("minecraft:fern"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(id: &str, fields: &[(&str, &str)]) -> PaletteBlock {
        PaletteBlock {
            id: id.into(),
            properties: fields
                .iter()
                .map(|(key, value)| (key.to_string(), value.to_string()))
                .collect(),
        }
    }

    #[test]
    fn structural_support_is_distinct_from_released_finishing_blocks() {
        assert!(!deferred(&block("minecraft:stone", &[]), |_| false));
        assert!(deferred(
            &block("minecraft:wall_torch", &[("facing", "west")]),
            |_| false
        ));
        assert!(deferred(&block("minecraft:activator_rail", &[]), |_| false));
        assert!(deferred(&block("minecraft:cocoa", &[]), |id| id == "minecraft:cocoa"));
        assert!(!deferred(&block("create:cart_assembler", &[]), |_| true));
        assert!(!deferred(
            &block("minecraft:grindstone", &[("face", "wall")]),
            |_| false
        ));
        assert_eq!(item_alias("minecraft:wall_torch"), Some("minecraft:torch"));
    }

    #[test]
    fn normal_copy_keeps_orientation_without_serializing_dynamic_contents() {
        let stairs = normalize(&block(
            "minecraft:oak_stairs",
            &[("waterlogged", "true"), ("facing", "east"), ("half", "top")],
        ));
        assert_eq!(stairs.properties["waterlogged"], "false");
        assert_eq!(stairs.properties["facing"], "east");
        assert_eq!(stairs.properties["half"], "top");
        assert_eq!(
            normalize(&block("minecraft:composter", &[("level", "7")])).properties["level"],
            "0"
        );
        let lava = normalize(&block("minecraft:lava_cauldron", &[]));
        assert_eq!(lava.id, "minecraft:cauldron");
        assert!(lava.properties.is_empty());
        let piston = normalize(&block("minecraft:piston", &[("extended", "true")]));
        assert_eq!(piston.properties["extended"], "false");
    }
}
