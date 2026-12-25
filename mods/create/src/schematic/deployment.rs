//! The released default Deploy tool anchors an unturned template around the clicked ground point.
use fastnbt::Value;
use moddedmc_api::{
    interaction::PreUseRay,
    player_transactions::{self, SlotEdit},
};

use super::{KEY, SCHEMATIC, template::Template};

pub(super) fn deploy(ctx: &PreUseRay<'_>, slot: u32) -> bool {
    if ctx.sneaking {
        return false;
    }
    let Some((ground, 1)) = ctx.block else {
        return false;
    };
    apply(ctx, slot, ground).unwrap_or(false)
}

fn apply(ctx: &PreUseRay<'_>, slot: u32, ground: moddedmc_api::Pos) -> Option<bool> {
    let saved = ctx.player.player_inventory_stack(slot)?;
    let mut item: Value = fastnbt::from_bytes(&saved).ok()?;
    if crate::processing_recipes::item_id(&item) != Some(SCHEMATIC)
        || crate::belt_inventory::count(&item) != 1
    {
        return None;
    }
    let Value::Compound(root) = &mut item else {
        return None;
    };
    let Value::Compound(components) = root.get_mut("components")? else {
        return None;
    };
    let Value::Compound(custom) = components.get_mut("minecraft:custom_data")? else {
        return None;
    };
    let Value::Compound(schematic) = custom.get_mut(KEY)? else {
        return None;
    };
    if schematic.get("Deployed") != Some(&Value::Byte(0)) {
        return Some(false);
    }
    let Value::ByteArray(payload) = schematic.get("Template")? else {
        return None;
    };
    let bytes: Vec<u8> = payload.iter().copied().map(i8::cast_unsigned).collect();
    let template = Template::read(&bytes)?;
    let ground_state = ctx.world.block_state(ground)?;
    if super::cannon::is_cannon(ground_state) {
        return Some(false);
    }
    let replaceable = moddedmc_api::content::state_properties::require()
        .ok()?
        .get(ground_state)?
        .replaceable;
    let y = ground.y.checked_add(i32::from(!replaceable))?;
    let anchor = template.anchor_for([ground.x, y, ground.z])?;
    schematic.insert(
        "Anchor".into(),
        Value::List(anchor.into_iter().map(Value::Int).collect()),
    );
    schematic.insert("Deployed".into(), Value::Byte(1));
    let replacement = fastnbt::to_bytes(&item).ok()?;
    Some(player_transactions::require().ok()?.compare(
        ctx.world,
        ctx.player,
        &[SlotEdit {
            slot,
            expected: &saved,
            replacement: &replacement,
        }],
        None,
    ))
}
