//! Base Create XP materials required by Enchantment Industry.
use std::{collections::HashMap, sync::OnceLock};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::{Block, BlockMaterial, Content, State},
    abi::ENTITY_SNEAKING,
    interaction::{ItemUse, ItemUsePhase, ItemUseResult},
    items::{self, Item, ItemDefaults},
    mobs::{self, Mobs},
};

pub const NUGGET: &str = "create:experience_nugget";
pub const BLOCK: &str = "create:experience_block";

static DEFAULTS: OnceLock<ItemDefaults> = OnceLock::new();
static MOBS: OnceLock<Mobs> = OnceLock::new();

pub fn require() -> Result<(), InterfaceUnavailable> {
    let _ = DEFAULTS.set(items::require_defaults()?);
    let _ = MOBS.set(mobs::require()?);
    Ok(())
}

pub fn register(content: Content, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let defaults = DEFAULTS.get().ok_or(RegistrationError::InvalidDefinition)?;
    let nbt = fastnbt::to_bytes(&Value::Compound(HashMap::from([
        ("id".into(), Value::String("minecraft:paper".into())),
        ("count".into(), Value::Int(1)),
        (
            "components".into(),
            Value::Compound(HashMap::from([(
                "minecraft:enchantment_glint_override".into(),
                Value::Byte(1),
            )])),
        ),
    ])))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    defaults.add_item(
        registry,
        &Item {
            id: NUGGET,
            display_name: "Nugget of Experience",
            carrier: "minecraft:paper",
            model: "create:item/experience_nugget",
        },
        &nbt,
    )?;
    content.add_block(
        registry,
        &Block {
            id: BLOCK,
            display_name: "Block of Experience",
            entity: "",
            item_model: "",
            states: &[State {
                properties: "",
                physical: "minecraft:sea_lantern",
                model: "create:block/experience_block",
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
            map_color: Some("color_light_green"),
        },
    )
}

// The original item emits three points per nugget and consumes one while
// sneaking, otherwise the whole stack. The host spawns ordinary XP orbs
// (including mending/pickup); their subdivision/velocity is host-owned.
pub fn use_item(context: &mut ItemUse<'_>) -> ItemUseResult {
    if context.phase != ItemUsePhase::Start {
        return ItemUseResult::Handled;
    }
    let Some(player) = context.player else {
        return ItemUseResult::Pass;
    };
    let Some(view) = player.view() else {
        return ItemUseResult::Pass;
    };
    let count = context.stack.count();
    let consume = if player.flags() & ENTITY_SNEAKING != 0 {
        count.min(1)
    } else {
        count
    };
    let Some(points) = consume.checked_mul(3).filter(|v| *v > 0) else {
        return ItemUseResult::Handled;
    };
    let [x, y, z] = view.position;
    if MOBS
        .get()
        .and_then(|mobs| mobs.award_experience(context.world, [x, y + 1.2, z], points))
        == Some(true)
    {
        context.stack.shrink(consume);
    }
    ItemUseResult::Handled
}
