//! Quark 4.1-490 SlimeInABucketModule and SlimeInABucketItem.
use std::{collections::HashMap, sync::OnceLock};

use fastnbt::{Value, nbt};
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    carried_item_ticks::{self, CarriedItem, CarriedItemTicks, InventoryTick},
    content::{Content, WorldExtension},
    effects::{self, Effects, SOUND_NEUTRAL},
    entities::{self, ENTITY_ALIVE, EntitiesExtension},
    interaction::{self, MobContainers, UseMob, UseOnBlock, UseResult},
    mobs::{self, Mobs},
    player_swing::{self, PlayerSwing},
    player_transactions::{self, SlotEdit, Transactions},
    worldgen_environment::{self, Environment},
};

pub(crate) const ID: &str = "quark:slime_in_a_bucket";
const SLIME: &str = "minecraft:slime";
const BUCKET: &str = "minecraft:bucket";
const DATA: &str = "minecraft:bucket_entity_data";
type Compound = HashMap<String, Value>;

struct Host {
    mobs: Mobs,
    containers: MobContainers,
    effects: Effects,
    swing: PlayerSwing,
    ticks: CarriedItemTicks,
    transactions: Transactions,
    environment: Environment,
}

static HOST: OnceLock<Host> = OnceLock::new();

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    if !crate::module_enabled("slime-in-a-bucket.json") {
        return Ok(());
    }
    content.require_extension(WorldExtension::GenerationSeed)?;
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::Movement)?;
    entities.require_extension(EntitiesExtension::Player)?;
    entities.require_extension(EntitiesExtension::PlayerInventory)?;
    let effects = effects::require()?;
    effects.require_game_events()?;
    let transactions = player_transactions::require()?;
    transactions.require_equipment()?;
    let _ = HOST.set(Host {
        mobs: mobs::require()?,
        containers: interaction::require_mob_containers()?,
        effects,
        swing: player_swing::require()?,
        ticks: carried_item_ticks::require()?,
        transactions,
        environment: worldgen_environment::require()?,
    });
    Ok(())
}

pub(crate) fn enabled() -> bool {
    HOST.get().is_some()
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    if let Some(host) = HOST.get() {
        host.ticks.register::<Bucket>(registry, ID)?;
    }
    Ok(())
}

fn tiny_slime(data: &Compound) -> bool {
    // Slime saves its size minus one.
    matches!(data.get("id"), Some(Value::String(id)) if id == SLIME)
        && data.get("Size") == Some(&Value::Int(0))
}

fn fill(saved: &[u8]) -> Option<Vec<u8>> {
    let data: Compound = fastnbt::from_bytes(saved).ok()?;
    if !tiny_slime(&data) {
        return None;
    }
    let mut components = Compound::new();
    if let Some(name) = data.get("CustomName") {
        components.insert(
            "minecraft:custom_name".into(),
            nbt!({"translate":"item.quark.slime_in_a_bucket.named", "with":[name], "italic":0_i8}),
        );
    }
    components.insert(DATA.into(), Value::Compound(data));
    fastnbt::to_bytes(&nbt!({"id": ID, "count": 1, "components": components})).ok()
}

pub(crate) fn capture(args: &mut UseMob<'_>) -> UseResult {
    let (Some(host), Some(mob), Some(player)) = (HOST.get(), args.mob, args.player) else {
        return UseResult::Pass;
    };
    if !matches!(mob.type_id(), "slime" | SLIME)
        || mob.flags() & ENTITY_ALIVE == 0
        || host.mobs.kind(mob).is_some()
        || args
            .stack
            .read()
            .as_deref()
            .and_then(crate::item_id)
            .as_deref()
            != Some(BUCKET)
    {
        return UseResult::Pass;
    }
    let Some(view) = mob.view() else {
        return UseResult::Pass;
    };
    if !host.containers.capture(args, fill) {
        return UseResult::Pass;
    }
    host.effects.emit_game_event(
        args.world,
        "minecraft:entity_interact",
        view.position,
        Some(player.id()),
    );
    UseResult::Consume
}

fn contents(stack: &[u8]) -> Option<Vec<u8>> {
    let root: Compound = fastnbt::from_bytes(stack).ok()?;
    match root.get("components") {
        None => Some(Vec::new()),
        Some(Value::Compound(components)) => match components.get(DATA) {
            None => Some(Vec::new()),
            Some(Value::Compound(data)) if tiny_slime(data) => fastnbt::to_bytes(data).ok(),
            _ => None,
        },
        _ => None,
    }
}

pub(crate) fn release(args: &mut UseOnBlock<'_>) -> UseResult {
    let (Some(host), Some(player)) = (HOST.get(), args.player) else {
        return UseResult::Pass;
    };
    let (Some(destination), Some(saved), Ok(empty)) = (
        crate::adjacent(args.position, args.face),
        args.stack.read().as_deref().and_then(contents),
        fastnbt::to_bytes(&nbt!({"id": BUCKET, "count": 1})),
    ) else {
        return UseResult::Fail;
    };
    let at = destination.center();
    let Some(release) = host.containers.release(args, SLIME, &saved, at, &empty) else {
        return UseResult::Fail;
    };
    host.effects
        .emit_game_event(args.world, "minecraft:entity_place", at, Some(player.id()));
    if let Some(player) = player.as_player() {
        host.swing.swing(player, release.main_hand);
    }
    host.effects.play_sound(
        args.world,
        args.position.center(),
        "minecraft:item.bucket.empty",
        SOUND_NEUTRAL,
        1.0,
        1.0,
    );
    UseResult::Consume
}

// WorldgenRandom.seedSlimeChunk promotes only the z square to long before scaling.
fn slime_seed(seed: u64, x: i32, z: i32) -> u64 {
    seed.wrapping_add_signed(i64::from(x.wrapping_mul(x).wrapping_mul(4_987_142)))
        .wrapping_add_signed(i64::from(x.wrapping_mul(5_947_611)))
        .wrapping_add_signed(i64::from(z.wrapping_mul(z)) * 4_392_871)
        .wrapping_add_signed(i64::from(z.wrapping_mul(389_711)))
        ^ 987_234_911
}

fn set_excited(before: &[u8], excited: bool) -> Option<Vec<u8>> {
    let mut stack: Compound = fastnbt::from_bytes(before).ok()?;
    if !matches!(stack.get("id"), Some(Value::String(item)) if item == ID) {
        return None;
    }
    let Value::Compound(components) = stack
        .entry("components".into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    else {
        return None;
    };
    let Value::Compound(model) = components
        .entry("minecraft:custom_model_data".into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    else {
        return None;
    };
    let Value::List(flags) = model
        .entry("flags".into())
        .or_insert_with(|| Value::List(Vec::new()))
    else {
        return None;
    };
    if matches!(flags.first(), Some(Value::Byte(n)) if *n != 0) == excited {
        return None;
    }
    if flags.is_empty() {
        flags.push(Value::Byte(1));
    } else {
        flags[0] = Value::Byte(i8::from(excited));
    }
    components.remove("!minecraft:custom_model_data");
    fastnbt::to_bytes(&stack).ok()
}

struct Bucket;

impl CarriedItem for Bucket {
    fn inventory_tick(event: InventoryTick<'_>) {
        let (Some(host), Some(seed), Some(view)) = (
            HOST.get(),
            event.world.generation_seed(),
            event.player.view(),
        ) else {
            return;
        };
        let [x, _, z] = view.position;
        let seed = slime_seed(seed, (x.floor() as i32) >> 4, (z.floor() as i32) >> 4);
        let Some(draw) = host
            .environment
            .legacy_random(seed)
            .and_then(|mut random| random.next_int(10))
        else {
            return;
        };
        let Some(before) = event.player.player_inventory_stack(event.slot) else {
            return;
        };
        if let Some(after) = set_excited(&before, draw == 0) {
            let edit = SlotEdit {
                slot: event.slot,
                expected: &before,
                replacement: &after,
            };
            host.transactions
                .compare_equipped(event.world, event.player, &[edit], None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_changes_keep_the_original_mob_and_other_stack_components() {
        let saved = nbt!({
            "id": SLIME, "Size": 0, "CustomName": {"text": "Sprout", "color": "green"},
            "Health": 1.0_f32, "UUID": fastnbt::IntArray::new(vec![24, 81, 8, 22])
        });
        let bucket = fill(&fastnbt::to_bytes(&saved).unwrap()).unwrap();
        assert!(set_excited(&bucket, false).is_none());
        let mut stack: Value = fastnbt::from_bytes(&bucket).unwrap();
        let Value::Compound(fields) = &mut stack else {
            unreachable!()
        };
        let Some(Value::Compound(components)) = fields.get_mut("components") else {
            unreachable!()
        };
        components.insert(
            "minecraft:custom_model_data".into(),
            nbt!({
                "flags": [0_i8, 1_i8], "strings": ["kept"]
            }),
        );
        let before = fastnbt::to_bytes(&stack).unwrap();
        let excited = set_excited(&before, true).unwrap();
        assert!(set_excited(&excited, true).is_none());
        let after = set_excited(&excited, false).unwrap();
        assert_eq!(fastnbt::from_bytes::<Value>(&after).unwrap(), stack);
        assert_eq!(
            fastnbt::from_bytes::<Value>(&contents(&after).unwrap()).unwrap(),
            saved
        );
    }

    #[test]
    fn invalid_saved_data_cannot_turn_into_a_fresh_slime() {
        for invalid in [
            nbt!({"id": "minecraft:magma_cube", "Size": 0}),
            nbt!({"id": SLIME, "Size": 1}),
            nbt!({"id": SLIME}),
        ] {
            assert!(fill(&fastnbt::to_bytes(&invalid).unwrap()).is_none());
            let stack = nbt!({"id": ID, "components": {"minecraft:bucket_entity_data": invalid}});
            assert!(contents(&fastnbt::to_bytes(&stack).unwrap()).is_none());
        }
    }

    #[test]
    fn seed_matches_java_for_signed_and_overflowing_chunk_coordinates() {
        assert_eq!(slime_seed(12345, -1, 0), 0xffff_ffff_c529_8a3b);
        assert_eq!(slime_seed(12345, 124_300, -138_200), 0x001d_f473_5e8b_042a);
    }
}
