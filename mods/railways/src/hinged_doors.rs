//! The released windowed and solid Locometal doors with ordinary hinges.
use moddedmc_api::{
    RegistrationError, Registry,
    block_physics::BlockPhysics,
    content::{self, Block, BlockMaterial, BlockUpdate, Content, State},
    interaction::{BlockUseResult, UseBlock},
};
use serde::Deserialize;

pub(super) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for &(color, label, map_color) in super::palettes::COLORS {
        let path = if label.is_empty() {
            "hinged_locometal_door".to_owned()
        } else {
            format!("{color}_hinged_locometal_door")
        };
        let id = format!("railways:{path}");
        let variants = std::array::from_fn::<_, 128, _>(|i| {
            let (facing, rotation) =
                [("north", 270), ("east", 0), ("south", 90), ("west", 180)][i / 32];
            let windowed = i & 1 != 0;
            let powered = i & 2 != 0;
            let open = i & 4 != 0;
            let upper = i & 8 != 0;
            let right = i & 16 != 0;
            let half = if upper { "upper" } else { "lower" };
            let hinge = if right { "right" } else { "left" };
            let physical =
                format!("facing={facing},half={half},hinge={hinge},open={open},powered={powered}");
            let model_half = if upper { "top" } else { "bottom" };
            let model_hinge = if right ^ open { "right" } else { "left" };
            let suffix = if windowed { "_windowed" } else { "" };
            let swing = if !open {
                0
            } else if right {
                270
            } else {
                90
            };
            (
                format!("{physical},windowed={windowed}"),
                format!("minecraft:iron_door[{physical}]"),
                format!(
                    "railways:block/palettes/{color}/hinged_door/block_{model_half}_{model_hinge}{suffix}"
                ),
                (rotation + swing) % 360,
            )
        });
        let states = variants
            .each_ref()
            .map(|(properties, physical, model, y)| State {
                properties,
                physical,
                model,
                rotating_model: "",
                x: 0,
                y: *y,
                orientation: [0.0, 0.0, 0.0, 1.0],
                shape: &[],
            });
        content.add_block(
            registry,
            &Block {
                id: &id,
                display_name: format!("{label} Hinged Locometal Door").trim(),
                entity: "",
                item_model: &format!("railways:item/{path}"),
                states: &states,
            },
            None,
        )?;
        content.set_block_material(
            registry,
            &id,
            &BlockMaterial {
                template: "minecraft:gold_block",
                hardness: None,
                map_color: Some(map_color),
            },
        )?;
        physics.set(registry, &id, 3.0, 6.0, true, "minecraft:netherite_block")?;
    }
    Ok(())
}

#[derive(Deserialize)]
struct HeldItem {
    id: String,
}

pub(super) fn use_block(context: &mut UseBlock<'_>) -> BlockUseResult {
    if !context.with_item {
        return BlockUseResult::Pass;
    }
    let Ok(content) = content::require() else {
        return BlockUseResult::Pass;
    };
    let Some(state) = content.describe_state(context.state) else {
        return BlockUseResult::Pass;
    };
    let Some((id, properties)) = state.strip_suffix(']').and_then(|s| s.split_once('[')) else {
        return BlockUseResult::Pass;
    };
    if !id.starts_with("railways:") || !id.ends_with("_locometal_door") {
        return BlockUseResult::Pass;
    }
    let held = context
        .stack
        .read()
        .and_then(|bytes| fastnbt::from_bytes::<HeldItem>(&bytes).ok());
    match held.as_ref().map(|stack| stack.id.as_str()) {
        Some("create:super_glue") => return BlockUseResult::Pass,
        Some("create:wrench") => {}
        _ => return BlockUseResult::TryEmptyHand,
    }
    if context.sneaking {
        return BlockUseResult::Pass;
    }
    if !context.player.is_some_and(|player| player.may_build()) {
        return BlockUseResult::Fail;
    }
    let properties = if properties.contains("windowed=false") {
        properties.replace("windowed=false", "windowed=true")
    } else {
        properties.replace("windowed=true", "windowed=false")
    };
    if let Some(state) = content.state(&format!("{id}[{properties}]"))
        && context.world.write(&[BlockUpdate {
            position: context.position,
            state,
            flags: content::UPDATE_ALL,
        }]) == 1
    {
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    }
}
