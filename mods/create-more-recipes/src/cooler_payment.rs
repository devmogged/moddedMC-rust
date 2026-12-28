//! Player fuel and its crafting remainder belong to the same decision as
//! the cooler's saved fuel. The visible heat is derived from those fields.
use super::*;
use moddedmc_api::player_transactions::{self, BlockEntityEdit};

type Tag = HashMap<String, Value>;

pub(super) fn require(api: Interaction) -> Result<(), InterfaceUnavailable> {
    api.require_extension(InteractionExtension::HandBlockTransaction)?;
    api.require_extension(InteractionExtension::HandBlockStateTransaction)?;
    player_transactions::require()?.require_block_drop()?;
    entities::require()?.require_extension(EntitiesExtension::SimulatedPlayer)?;
    stacks::require()?.require_extension(stacks::StacksExtension::Component)
}

// Java checks the item's own remainder first, then explicitly handles powder
// snow. The arm and player must see the same complete stack, components included.
pub(super) fn remainder(id: &str, held: &[u8]) -> Option<Vec<u8>> {
    let bytes = match CRAFTING.get()?.remainder(held).filter(|b| !b.is_empty()) {
        Some(bytes) => bytes,
        None if id == "minecraft:powder_snow_bucket" => item_nbt("minecraft:bucket")?,
        None => return Some(Vec::new()),
    };
    if bytes.len() > stacks::MAX_STACK_BYTES {
        return None;
    }
    let info = STACKS.get()?.info(&bytes)?;
    (info.count > 0 && info.count <= info.max_count).then_some(bytes)
}

fn with_count(mut tag: Tag, count: u32) -> Option<Vec<u8>> {
    tag.insert("count".to_owned(), Value::Int(i32::try_from(count).ok()?));
    fastnbt::to_bytes(&tag).ok()
}

fn debit(held: &[u8], count: u32) -> Option<Vec<u8>> {
    match count.checked_sub(1)? {
        0 => Some(Vec::new()),
        left => with_count(fastnbt::from_bytes(held).ok()?, left),
    }
}

fn merge(saved: &[u8], product: &[u8]) -> Option<Vec<u8>> {
    let items = STACKS.get()?;
    let source: Tag = fastnbt::from_bytes(product).ok()?;
    let target: Tag = fastnbt::from_bytes(saved).ok()?;
    if source.get("id")? != target.get("id")?
        || !items.matches_components(saved, product, true, true)?
    {
        return None;
    }
    let info = items.info(saved)?;
    let total = info.count.checked_add(items.info(product)?.count)?;
    if total > info.max_count {
        return None;
    }
    with_count(target, total)
}

pub(super) fn settle(
    ctx: &UseBlock<'_>,
    before: CoolerEntry,
    next: &mut CoolerEntry,
    id: &str,
) -> Option<()> {
    let old = states().snapshot(ctx.world, ctx.position)?;
    let saved: CoolerSaved = fastnbt::from_bytes(&old.nbt).ok()?;
    if old.state != ctx.state
        || before.unsaved
        || saved.restore(before.state_heat) != before.cooler
        || saved.goggles != before.goggles
        || saved.train_hat != before.train_hat
    {
        return None;
    }
    let after = next.encoded(&old.nbt)?;
    let held = ctx.stack.read()?;
    let left = debit(&held, ctx.stack.count())?;
    let product = remainder(id, &held)?;
    let heat = next.cooler.heat();
    let state = states().lookup(next.facing, heat)?;
    let committed = if !left.is_empty() && !product.is_empty() {
        // Multiple player slots (or a durable overflow drop) share the entity
        // edit. As on reload, update_state projects heat from committed fuel.
        player_transactions::require().ok()?.exchange_held(
            ctx,
            &held,
            &left,
            &product,
            Some(BlockEntityEdit {
                position: ctx.position,
                expected: &old,
                replacement: &after,
            }),
            |stack| merge(stack, &product),
        )
    } else {
        let hand = if left.is_empty() { &product } else { &left };
        if state == old.state {
            ctx.compare_hand_block(&held, hand, &old, &after)
        } else if ctx.compare_hand_block_state(&held, hand, &old, state, &after) {
            next.state_heat = heat;
            true
        } else {
            false
        }
    };
    committed.then_some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debit_keeps_the_complete_component_patch() {
        let mut original = Tag::from([
            ("id".into(), Value::String("minecraft:snow_block".into())),
            ("count".into(), Value::Int(2)),
            (
                "components".into(),
                Value::Compound(Tag::from([(
                    "minecraft:custom_data".into(),
                    Value::Compound(Tag::from([("Marker".into(), Value::Int(2688))])),
                )])),
            ),
        ]);
        let bytes = fastnbt::to_bytes(&original).unwrap();
        let left: Tag = fastnbt::from_bytes(&debit(&bytes, 2).unwrap()).unwrap();
        original.insert("count".into(), Value::Int(1));
        assert_eq!(left, original);
        assert!(debit(&bytes, 0).is_none());
        assert!(debit(&[], 2).is_none());
        let last = fastnbt::to_bytes(&left).unwrap();
        assert!(debit(&last, 1).unwrap().is_empty());
    }

    #[test]
    fn saved_fuel_preserves_foreign_data_and_gear() {
        let mut entry = CoolerEntry {
            facing: 1,
            state_heat: Heat::Idle,
            cooler: Cooler::default(),
            goggles: true,
            train_hat: true,
            unsaved: false,
        };
        assert!(entry.cooler.refuel(Fuel::Special, false, false));
        let original = Tag::from([
            ("GuardToken".into(), Value::Int(2688)),
            ("isCreative".into(), Value::Byte(1)),
        ]);
        let encoded = entry
            .encoded(&fastnbt::to_bytes(&original).unwrap())
            .unwrap();
        let after: Tag = fastnbt::from_bytes(&encoded).unwrap();
        assert_eq!(after["GuardToken"], Value::Int(2688));
        assert_eq!(after["fuelLevel"], Value::Int(2));
        assert_eq!(after["burnTimeRemaining"], Value::Int(3200));
        assert_eq!(after["Goggles"], Value::Byte(1));
        assert_eq!(after["TrainHat"], Value::Byte(1));
        assert!(!after.contains_key("isCreative"));
        assert!(entry.encoded(&[]).is_none());
    }
}
