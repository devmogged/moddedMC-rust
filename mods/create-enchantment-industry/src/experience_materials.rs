//! Super XP material from Fabric 2.5.4. It inherits Create's ordinary
//! ExperienceNuggetItem use behaviour (three XP); super fuel is a separate property.

use moddedmc_api::{
    RegistrationError, Registry,
    content::{Block, BlockMaterial, Content, State},
    abi::ENTITY_SNEAKING,
    interaction::{ItemUse, ItemUsePhase, ItemUseResult},
    mobs::Mobs,
};

const BLOCK: &str = "create_enchantment_industry:super_experience_block";
const NUGGET: &str = "create_enchantment_industry:super_experience_nugget";

pub fn register(content: Content, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    content.add_block(
        registry,
        &Block {
            id: BLOCK,
            display_name: "Block of Super Experience",
            entity: "",
            item_model: "",
            states: &[State {
                properties: "",
                physical: "minecraft:sea_lantern",
                model: "create_enchantment_industry:block/super_experience_block",
                rotating_model: "",
                x: 0,
                y: 0,
                orientation: [0.0, 0.0, 0.0, 1.0],
                shape: &[],
            }],
        },
        None,
    )?;
    content.set_block_material(
        registry,
        BLOCK,
        &BlockMaterial {
            template: "minecraft:amethyst_block",
            hardness: Some(3.0),
            map_color: Some("diamond"),
        },
    )
}

fn use_amount(count: u32, sneak: bool) -> Option<(u32, u32)> {
    let consume = if sneak { count.min(1) } else { count };
    Some((consume, consume.checked_mul(3).filter(|v| *v > 0)?))
}

pub fn use_item(context: &mut ItemUse<'_>, mobs: Option<Mobs>) -> ItemUseResult {
    if context.item != NUGGET {
        return ItemUseResult::Pass;
    }
    if context.phase != ItemUsePhase::Start {
        return ItemUseResult::Handled;
    }
    let Some(player) = context.player else {
        return ItemUseResult::Pass;
    };
    let Some(view) = player.view() else {
        return ItemUseResult::Pass;
    };
    let Some((consume, points)) =
        use_amount(context.stack.count(), player.flags() & ENTITY_SNEAKING != 0)
    else {
        return ItemUseResult::Handled;
    };
    let [x, y, z] = view.position;
    if mobs.and_then(|api| api.award_experience(context.world, [x, y + 1.2, z], points))
        == Some(true)
    {
        context.stack.shrink(consume);
    }
    ItemUseResult::Handled
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn super_nuggets_have_inherited_three_xp_and_sneak_consumes_one() {
        assert_eq!(use_amount(64, false), Some((64, 192)));
        assert_eq!(use_amount(64, true), Some((1, 3)));
        assert_eq!(use_amount(0, true), None);
        assert_eq!(use_amount(u32::MAX, false), None);
    }
}
