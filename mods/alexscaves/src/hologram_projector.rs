//! Ordinary Holocoder capture and the Hologram Projector's saved selection.
//! Registration of the item and block remains in cave_gear and cave_devices.
use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{Content, World, WorldExtension},
    effects, entities,
    interaction::{self, BlockUseResult, InteractionExtension, UseBlock, UseMob, UseResult},
    mobs, player_swing, player_transactions,
};

type Nbt = HashMap<String, Value>;

const CODER: &str = "alexscaves:holocoder";
pub(crate) const ID: &str = "alexscaves:hologram_projector";
const PLAYER: &str = "minecraft:player";
const BOUND_UUID: &str = "BoundEntityUUID";
const BOUND_TAG: &str = "BoundEntityTag";
const ENTITY_TYPE: &str = "EntityType";
const ENTITY_TAG: &str = "EntityTag";
const PLAYER_UUID: &str = "LastPlayerUUID";
const ROTATION: &str = "Rotation";

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::DescribeState)?;
    content.require_extension(WorldExtension::ContentEntityTransaction)?;
    content.require_extension(WorldExtension::BestNeighborSignal)?;
    content.require_active_entity_tick_end()?;
    let interaction = interaction::require()?;
    interaction.require_extension(InteractionExtension::BlockUse)?;
    interaction.require_extension(InteractionExtension::PreLivingUse)?;
    interaction.require_extension(InteractionExtension::HandBlockTransaction)?;
    let entities = entities::require()?;
    entities.require_extension(entities::EntitiesExtension::Movement)?;
    entities.require_extension(entities::EntitiesExtension::Player)?;
    entities.require_registry_id()?;
    mobs::require()?.require_extension(mobs::MobsExtension::Taming)?;
    mobs::require_storage()?;
    mobs::require_durable_storage()?;
    player_swing::require()?;
    effects::require()?;
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    interaction::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .on_pre_use_living(registry, capture)
}

fn text<'a>(data: &'a Nbt, key: &str) -> Option<&'a str> {
    match data.get(key)? {
        Value::String(value) => Some(value),
        _ => None,
    }
}

fn compound<'a>(data: &'a Nbt, key: &str) -> Option<&'a Nbt> {
    match data.get(key)? {
        Value::Compound(value) => Some(value),
        _ => None,
    }
}

fn uuid(data: &Nbt, key: &str) -> Option<[u8; 16]> {
    match data.get(key)? {
        Value::IntArray(value) => crate::gum_worm::decode(value),
        _ => None,
    }
}

fn custom(data: &Nbt) -> Option<&Nbt> {
    compound(compound(data, "components")?, "minecraft:custom_data")
}

fn insert_capture(stack: &mut Nbt, kind: &str, id: [u8; 16], mut saved: Nbt) -> Option<()> {
    if text(stack, "id") != Some(CODER) || id == [0; 16] {
        return None;
    }
    let Value::Compound(components) = stack
        .entry("components".into())
        .or_insert_with(|| Value::Compound(Nbt::new()))
    else {
        return None;
    };
    let Value::Compound(data) = components
        .entry("minecraft:custom_data".into())
        .or_insert_with(|| Value::Compound(Nbt::new()))
    else {
        return None;
    };
    saved.insert("id".into(), Value::String(kind.into()));
    saved.insert("UUID".into(), Value::IntArray(crate::gum_worm::words(id)));
    data.insert(
        BOUND_UUID.into(),
        Value::IntArray(crate::gum_worm::words(id)),
    );
    data.insert(BOUND_TAG.into(), Value::Compound(saved));
    Some(())
}

fn capture(ctx: &mut UseMob<'_>) -> UseResult {
    let Some(before) = ctx.stack.read() else {
        return UseResult::Pass;
    };
    let Ok(mut stack) = fastnbt::from_bytes::<Nbt>(&before) else {
        return UseResult::Pass;
    };
    if text(&stack, "id") != Some(CODER) {
        return UseResult::Pass;
    }
    let (Some(player), Some(target), Ok(mobs)) = (ctx.player, ctx.mob, mobs::require()) else {
        return UseResult::Fail;
    };
    let kind = crate::mob_catalog::logical_entity_id(target);
    if kind == "minecraft:armor_stand"
        || !mobs.health(target).is_some_and(|(health, _)| health > 0.)
    {
        // Released interaction excludes armor stands and dead entities.
        return UseResult::Pass;
    }
    if ctx.stack.count() != 1 {
        return UseResult::Fail;
    }
    // The ordinary clicked main hand frees one main inventory slot. For an
    // offhand click require a complete observed inventory with a free main slot:
    // the native overflow drop does not reproduce the release's immediate
    // pickup/thrower metadata, so never claim or silently approximate it.
    if !ctx.main_hand
        && !player_transactions::require_archive_transfers()
            .ok()
            .and_then(|inventory| inventory.snapshot(player))
            .is_some_and(|image| {
                image
                    .slots
                    .get(..36)
                    .is_some_and(|slots| slots.iter().any(Vec::is_empty))
            })
    {
        return UseResult::Fail;
    }
    let Some(id) = mobs.uuid(target) else {
        return UseResult::Fail;
    };
    let saved = if target.as_player().is_some() && kind == PLAYER {
        Nbt::new()
    } else {
        let Ok(admission) = mobs::require_durable_storage() else {
            return UseResult::Fail;
        };
        if admission.storable_hostile(target).is_none() {
            return UseResult::Fail;
        }
        let Some(bytes) = mobs::require_storage()
            .ok()
            .and_then(|storage| storage.save(target))
        else {
            return UseResult::Fail;
        };
        let Ok(saved) = fastnbt::from_bytes::<Nbt>(&bytes) else {
            return UseResult::Fail;
        };
        // The source's nonplayer entity is serialized, never removed or restored.
        if uuid(&saved, "UUID") != Some(id) {
            return UseResult::Fail;
        }
        saved
    };
    if insert_capture(&mut stack, kind, id, saved).is_none() {
        return UseResult::Fail;
    }
    let Ok(after) = fastnbt::to_bytes(&stack) else {
        return UseResult::Fail;
    };
    if after.len() > abi::MAX_STACK_BYTES || !ctx.stack.write(&[]) {
        return UseResult::Fail;
    }
    // The host publishes the staged empty hand before native inventory insertion
    // and refreshes it after. A false give precedes inventory mutation.
    if !ctx.give(&after) {
        ctx.stack.write(&before);
        return UseResult::Fail;
    }
    if let (Some(player), Ok(swing)) = (player.as_player(), player_swing::require()) {
        swing.swing(player, ctx.main_hand);
    }
    UseResult::Success
}

pub(crate) fn is_projector(state: u32) -> bool {
    crate::CONTENT
        .get()
        .and_then(|content| content.describe_state(state))
        .is_some_and(|desc| desc.split('[').next() == Some(ID))
}

fn source_selection(stack: &Nbt, player: [u8; 16]) -> (String, Nbt) {
    // Ordinary captured tags come only from the live binding above. Registry
    // validation of arbitrary malformed or admin-injected entity tags is held.
    if let Some(data) = custom(stack)
        && let Some(tag) = compound(data, BOUND_TAG)
        && let Some(kind) = text(tag, "id")
        && kind.contains(':')
        && let Some(id) = uuid(data, BOUND_UUID)
        && uuid(tag, "UUID") == Some(id)
    {
        return (kind.into(), tag.clone());
    }
    // The released unbound case records the clicking player's identity, not a
    // spawned entity or carrier. Player type is kept outside the tag.
    let mut tag = Nbt::new();
    tag.insert(
        "UUID".into(),
        Value::IntArray(crate::gum_worm::words(player)),
    );
    (PLAYER.into(), tag)
}

fn set_selection(data: &mut Nbt, kind: String, tag: Nbt, yaw: f32) {
    data.insert(ENTITY_TYPE.into(), Value::String(kind));
    data.insert(ENTITY_TAG.into(), Value::Compound(tag));
    data.insert(ROTATION.into(), Value::Float(yaw));
    data.remove(PLAYER_UUID);
}

pub(crate) fn use_block(ctx: &mut UseBlock<'_>) -> Option<BlockUseResult> {
    if !ctx.with_item || ctx.sneaking || !is_projector(ctx.state) {
        return None;
    }
    let before = ctx.stack.read()?;
    let stack = fastnbt::from_bytes::<Nbt>(&before).ok()?;
    if text(&stack, "id") != Some(CODER) {
        return None;
    }
    Some(use_projector(ctx, &stack, &before).unwrap_or(BlockUseResult::Fail))
}

fn use_projector(ctx: &mut UseBlock<'_>, stack: &Nbt, before: &[u8]) -> Option<BlockUseResult> {
    let player = ctx.player?;
    let id = mobs::require().ok()?.uuid(player)?;
    let yaw = player.view()?.head_yaw;
    if !yaw.is_finite() || ctx.stack.count() != 1 {
        return None;
    }
    let snapshot = ctx.world.entity_snapshot(ctx.position)?;
    if snapshot.state != ctx.state || !is_projector(snapshot.state) {
        return None;
    }
    let mut data: Nbt = fastnbt::from_bytes(&snapshot.nbt).ok()?;
    let old = data.clone();
    let (kind, tag) = source_selection(stack, id);
    set_selection(&mut data, kind, tag, yaw);
    let changed = data != old;
    let after = fastnbt::to_bytes(&data).ok()?;
    let committed = if ctx.creative {
        !changed || ctx.world.compare_entity(ctx.position, &snapshot, &after)
    } else if !changed {
        // A repeated identical selection still costs one item in the release.
        ctx.stack.write(&[])
    } else {
        ctx.compare_hand_block(before, &[], &snapshot, &after)
    };
    if !committed {
        return None;
    }
    if let Ok(fx) = effects::require() {
        let p = ctx.position;
        fx.play_sound(
            ctx.world,
            [
                f64::from(p.x) + 0.5,
                f64::from(p.y) + 0.5,
                f64::from(p.z) + 0.5,
            ],
            "alexscaves:hologram_stop",
            effects::SOUND_BLOCKS,
            1.,
            1.,
        );
    }
    Some(BlockUseResult::Success)
}

fn advance(data: &mut Nbt, signal: u8) -> Option<bool> {
    let mut changed = false;
    if text(data, ENTITY_TYPE) == Some(PLAYER)
        && !data.contains_key(PLAYER_UUID)
        && let Some(tag) = compound(data, ENTITY_TAG)
        && let Some(id) = uuid(tag, "UUID")
    {
        data.insert(
            PLAYER_UUID.into(),
            Value::IntArray(crate::gum_worm::words(id)),
        );
        changed = true;
    }
    if signal > 0 {
        let angle = match data.get(ROTATION) {
            None => 0.,
            Some(Value::Float(angle)) if angle.is_finite() => *angle,
            _ => return None,
        };
        let next = angle + f32::from(signal);
        if !next.is_finite() {
            return None;
        }
        data.insert(ROTATION.into(), Value::Float(next));
        changed = true;
    }
    Some(changed)
}

pub(crate) fn tick(world: World<'_>, pos: Pos, state: u32, incarnation: u64) {
    let Some(snapshot) = world
        .entity_snapshot(pos)
        .filter(|snap| snap.state == state && snap.incarnation == incarnation)
    else {
        return;
    };
    let Ok(mut data) = fastnbt::from_bytes::<Nbt>(&snapshot.nbt) else {
        return;
    };
    if advance(&mut data, world.best_neighbor_signal(pos)) != Some(true) {
        return;
    }
    if let Ok(after) = fastnbt::to_bytes(&data) {
        world.compare_entity(pos, &snapshot, &after);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TARGET: [u8; 16] = [1; 16];
    const OWNER: [u8; 16] = [2; 16];

    fn coder() -> Nbt {
        fastnbt::from_bytes(
            &fastnbt::to_bytes(&fastnbt::nbt!({
                "id": CODER, "count": 1i32,
                "components": {"minecraft:custom_data": {"PaidMarker": 4321i32}}
            }))
            .unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn binding_keeps_paid_tag_and_exact_snapshot_identity() {
        let mut stack = coder();
        let mut saved = Nbt::new();
        saved.insert("Health".into(), Value::Float(8.));
        insert_capture(&mut stack, "alexscaves:gummy_bear", TARGET, saved).unwrap();
        let custom = custom(&stack).unwrap();
        assert_eq!(custom.get("PaidMarker"), Some(&Value::Int(4321)));
        assert_eq!(uuid(custom, BOUND_UUID), Some(TARGET));
        let (kind, tag) = source_selection(&stack, OWNER);
        assert_eq!(kind, "alexscaves:gummy_bear");
        assert_eq!(uuid(&tag, "UUID"), Some(TARGET));
        assert_eq!(tag.get("Health"), Some(&Value::Float(8.)));
    }

    #[test]
    fn unbound_player_replaces_old_projection_and_rotates_by_strength() {
        let (kind, tag) = source_selection(&coder(), OWNER);
        let mut data = Nbt::new();
        data.insert(
            PLAYER_UUID.into(),
            Value::IntArray(crate::gum_worm::words(TARGET)),
        );
        set_selection(&mut data, kind, tag, 30.);
        assert!(!data.contains_key(PLAYER_UUID));
        assert_eq!(advance(&mut data, 0), Some(true));
        assert_eq!(uuid(&data, PLAYER_UUID), Some(OWNER));
        assert_eq!(advance(&mut data, 0), Some(false));
        assert_eq!(advance(&mut data, 3), Some(true));
        assert_eq!(advance(&mut data, 15), Some(true));
        assert_eq!(data.get(ROTATION), Some(&Value::Float(48.)));
    }
}
