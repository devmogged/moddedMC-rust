//! Windowed and solid Locometal trapdoor states from the release palette.
use moddedmc_api::{
    RegistrationError, Registry,
    block_physics::BlockPhysics,
    content::{self, Block, BlockMaterial, BlockUpdate, Content, State},
    interaction::{BlockUseResult, UseBlock},
};
use serde::Deserialize;

const STYLE: &str = "locometal_trapdoor";

pub(super) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for &(color, label, map_color) in super::palettes::COLORS {
        let path = if label.is_empty() {
            STYLE.to_owned()
        } else {
            format!("{color}_{STYLE}")
        };
        let id = format!("railways:{path}");
        let variants = std::array::from_fn::<_, 128, _>(|i| {
            let (facing, rotation) =
                [("north", 0), ("east", 90), ("south", 180), ("west", 270)][i / 32];
            let windowed = i & 1 != 0;
            let waterlogged = i & 2 != 0;
            let powered = i & 4 != 0;
            let open = i & 8 != 0;
            let top = i & 16 != 0;
            let half = if top { "top" } else { "bottom" };
            let physical = format!(
                "facing={facing},half={half},open={open},powered={powered},waterlogged={waterlogged}"
            );
            let model = if open { "open" } else { half };
            let window = if windowed { "windowed_" } else { "" };
            let flip = open && top;
            (
                format!("{physical},windowed={windowed}"),
                format!("minecraft:iron_trapdoor[{physical}]"),
                format!("railways:block/palettes/{color}/trapdoors/{window}trapdoor_{model}"),
                if flip { 180 } else { 0 },
                (rotation + if flip { 180 } else { 0 }) % 360,
            )
        });
        let states = variants
            .each_ref()
            .map(|(properties, physical, model, x, y)| State {
                properties,
                physical,
                model,
                rotating_model: "",
                x: *x,
                y: *y,
                orientation: [0.0, 0.0, 0.0, 1.0],
                shape: &[],
            });
        content.add_block(
            registry,
            &Block {
                id: &id,
                display_name: format!("{label} Locometal Trapdoor").trim(),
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

pub(super) fn wrench(context: &mut UseBlock<'_>) -> BlockUseResult {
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
    if !id.starts_with("railways:") || !id.ends_with(STYLE) {
        return BlockUseResult::Pass;
    }
    if !context
        .stack
        .read()
        .and_then(|bytes| fastnbt::from_bytes::<HeldItem>(&bytes).ok())
        .is_some_and(|stack| stack.id == "create:wrench")
    {
        return BlockUseResult::TryEmptyHand;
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
