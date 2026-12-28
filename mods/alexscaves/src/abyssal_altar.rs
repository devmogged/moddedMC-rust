//! Abyssal Altar slot and six-tick withdrawal queue from Alex's Caves 2.0.2.
use std::collections::HashMap;

use fastnbt::{ByteArray, Value};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, block_output,
    block_ticks::{self, ScheduledBlock},
    content::{Content, NativeBlockDrop, World, WorldExtension},
    entities,
    interaction::{self, BlockUseResult, InteractionExtension, UseBlock},
    mobs,
    player_transactions::{self, BlockEntityEdit},
};

pub(crate) const ID: &str = "alexscaves:abyssal_altar";
pub(crate) const OFFER: &str = "AbyssalOffering";
pub(crate) const POSSESSION: &str = "AbyssalOfferingPlayer";
pub(crate) const PENDING: &str = "AbyssalPendingReturn";
const RECIPIENT: &str = "AbyssalReturnPlayer";
const DUE: &str = "AbyssalReturnTick";
const DELAY: u32 = 6;
pub(crate) type Nbt = HashMap<String, Value>;

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::GameTime)?;
    content.require_extension(WorldExtension::CompareState)?;
    let interaction = interaction::require()?;
    for extension in [
        InteractionExtension::BlockUse,
        InteractionExtension::BlockUseAllowed,
        InteractionExtension::HandBlockTransaction,
    ] {
        interaction.require_extension(extension)?;
    }
    block_ticks::require()?;
    block_output::require_positioned()?;
    player_transactions::require_durable_block_overflow_give()?;
    entities::require()?;
    mobs::require()?;
    crate::deep_one_barter::require(content)?;
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    block_ticks::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register::<Altar>(registry, ID)
}

pub(crate) fn altar_states(state: u32) -> Option<(bool, u32)> {
    let content = crate::CONTENT.get()?;
    let description = content.describe_state(state)?;
    let properties = description
        .strip_prefix("alexscaves:abyssal_altar[")?
        .strip_suffix(']')?;
    let active = properties
        .split(',')
        .find_map(|p| p.strip_prefix("active="))?
        .parse()
        .ok()?;
    let water = properties
        .split(',')
        .find_map(|p| p.strip_prefix("waterlogged="))?
        .parse::<bool>()
        .ok()?;
    let inactive = content.state(&format!("{ID}[active=false,waterlogged={water}]"))?;
    Some((active, inactive))
}

pub(crate) fn activation(state: u32, active: bool) -> Option<u32> {
    let content = crate::CONTENT.get()?;
    let desc = content.describe_state(state)?;
    let _ = altar_states(state)?;
    content.state(&desc.replace(&format!("active={}", !active), &format!("active={active}")))
}

fn split_one(raw: &[u8], count: u32) -> Option<(Nbt, Vec<u8>)> {
    let mut hand: Nbt = fastnbt::from_bytes(raw).ok()?;
    if count == 0
        || count > 99
        || !matches!(hand.get("id"), Some(Value::String(id)) if id != "minecraft:air")
    {
        return None;
    }
    if hand
        .get("count")
        .is_some_and(|n| n != &Value::Int(count as i32))
    {
        return None;
    }
    let mut offering = hand.clone();
    offering.insert("count".to_owned(), Value::Int(1));
    let remaining = if count == 1 {
        Vec::new()
    } else {
        hand.insert("count".to_owned(), Value::Int(count as i32 - 1));
        fastnbt::to_bytes(&hand).ok()?
    };
    Some((offering, remaining))
}

pub(crate) fn uuid_tag(uuid: [u8; 16]) -> Value {
    Value::ByteArray(ByteArray::new(uuid.map(|byte| byte as i8).to_vec()))
}

pub(crate) fn uuid(nbt: &Nbt, key: &str) -> Option<[u8; 16]> {
    let Value::ByteArray(bytes) = nbt.get(key)? else {
        return None;
    };
    let bytes: [i8; 16] = bytes.iter().copied().collect::<Vec<_>>().try_into().ok()?;
    Some(bytes.map(|byte| byte as u8))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Click {
    Pass,
    Deposit,
    Withdraw,
    Busy,
}

fn decide(sneak: bool, has_hand: bool, offered: bool, pending: bool) -> Click {
    if sneak {
        Click::Pass
    } else if offered {
        if pending {
            Click::Busy
        } else {
            Click::Withdraw
        }
    } else if has_hand {
        Click::Deposit
    } else {
        Click::Pass
    }
}

pub(crate) fn use_block(ctx: &UseBlock<'_>) -> Option<BlockUseResult> {
    let (active, inactive) = altar_states(ctx.state)?;
    if ctx.sneaking {
        return Some(BlockUseResult::Pass);
    }
    if !ctx.block_use_allowed(false) {
        return Some(BlockUseResult::Fail);
    }
    Some(perform(ctx, active, inactive).unwrap_or(BlockUseResult::Fail))
}

fn perform(ctx: &UseBlock<'_>, active: bool, inactive: u32) -> Option<BlockUseResult> {
    let player = ctx.player?;
    let player_id = mobs::require().ok()?.uuid(player)?;
    let before = ctx.world.entity_snapshot(ctx.position)?;
    if before.state != ctx.state {
        return None;
    }
    let mut nbt: Nbt = fastnbt::from_bytes(&before.nbt).ok()?;
    let has_hand = ctx.with_item && ctx.stack.count() != 0;
    let result = match decide(
        ctx.sneaking,
        has_hand,
        nbt.contains_key(OFFER),
        nbt.contains_key(PENDING),
    ) {
        Click::Pass => return Some(BlockUseResult::Pass),
        Click::Busy => return Some(BlockUseResult::Consume),
        Click::Deposit => {
            let hand = ctx.stack.read()?;
            let (stack, remaining) = split_one(&hand, ctx.stack.count())?;
            let pearl =
                matches!(stack.get("id"), Some(Value::String(id)) if id == "alexscaves:pearl");
            nbt.insert(OFFER.into(), Value::Compound(stack));
            nbt.insert(POSSESSION.into(), uuid_tag(player_id));
            let replacement = fastnbt::to_bytes(&nbt).ok()?;
            let committed = if ctx.creative {
                ctx.world
                    .compare_entity(ctx.position, &before, &replacement)
            } else {
                ctx.compare_hand_block(&hand, &remaining, &before, &replacement)
            };
            if committed && pearl {
                crate::deep_one_reputation::pearl_offered(player);
            }
            committed
        }
        Click::Withdraw => {
            let now = ctx.world.game_time()?;
            let Value::Compound(offered) = nbt.remove(OFFER)? else {
                return None;
            };
            nbt.remove(POSSESSION);
            nbt.insert(PENDING.into(), Value::Compound(offered));
            nbt.insert(RECIPIENT.into(), uuid_tag(player_id));
            nbt.insert(
                DUE.into(),
                Value::Long(now.saturating_add(i64::from(DELAY))),
            );
            let replacement = fastnbt::to_bytes(&nbt).ok()?;
            let ticks = block_ticks::require().ok()?;
            if !ctx
                .world
                .compare_entity(ctx.position, &before, &replacement)
            {
                return None;
            }
            if active {
                // Item custody is committed before the visual state changes.
                ctx.world
                    .compare_state(ctx.position, before.state, inactive);
            }
            ticks.schedule(ctx.world, ctx.position, DELAY);
            true
        }
    };
    if result {
        schedule(ctx.world, ctx.position, DELAY);
    }
    Some(if result {
        BlockUseResult::Consume
    } else {
        BlockUseResult::Fail
    })
}

struct Altar;

impl ScheduledBlock for Altar {
    const PLACED: Option<fn(World<'_>, Pos, u32)> = Some(Self::tick);

    fn tick(world: World<'_>, pos: Pos, state: u32) {
        let Some((active, inactive)) = altar_states(state) else {
            return;
        };
        let Some(expected) = world
            .entity_snapshot(pos)
            .filter(|snapshot| snapshot.state == state)
        else {
            return;
        };
        let Ok(mut nbt) = fastnbt::from_bytes::<Nbt>(&expected.nbt) else {
            return;
        };
        let Some(Value::Compound(stack)) = nbt.remove(PENDING) else {
            if let Some(now) = world.game_time() {
                crate::deep_one_barter::call(world, pos, &expected, nbt, now);
            }
            return;
        };
        let Some(now) = world.game_time() else {
            return;
        };
        let Some(Value::Long(due)) = nbt.remove(DUE) else {
            return;
        };
        if now < due {
            schedule(
                world,
                pos,
                (due.saturating_sub(now)).clamp(1, i64::from(DELAY)) as u32,
            );
            return;
        }
        if active {
            // Recover a prepared return whose cosmetic deactivation did not finish.
            world.compare_state(pos, state, inactive);
            schedule(world, pos, 1);
            return;
        }
        let recipient = uuid(&nbt, RECIPIENT);
        nbt.remove(RECIPIENT);
        let (Ok(after), Ok(bytes)) = (fastnbt::to_bytes(&nbt), fastnbt::to_bytes(&stack)) else {
            return;
        };
        let block = || BlockEntityEdit {
            position: pos,
            expected: &expected,
            replacement: &after,
        };
        let gave = recipient.and_then(|id| {
            entities::require()
                .ok()?
                .with_entity_uuid(world, id, |local, player| {
                    player_transactions::require_durable_block_overflow_give()
                        .is_ok_and(|give| give.give_block(local, player, &bytes, block()))
                })
        });
        let done = match gave {
            Some(committed) => committed,
            // Preserve custody when the interacting player is no longer loaded after restart.
            None => block_output::require_positioned().is_ok_and(|output| {
                let [x, y, z] = pos.center();
                output.item(world, block(), &bytes, [x, y + 0.5, z], [0.0, 0.2, 0.0])
            }),
        };
        if !done
            || nbt.contains_key(OFFER)
            || nbt.contains_key(crate::deep_one_barter::CLAIM)
            || nbt.contains_key(crate::deep_one_barter::REWARD)
        {
            schedule(world, pos, 1);
        }
    }
}

pub(crate) fn on_changes(world: World<'_>, events: &[moddedmc_api::content::ContentEvent]) {
    for event in events {
        if event.reason == moddedmc_api::content::LOADED && altar_states(event.state).is_some() {
            schedule(world, event.position, 1);
        }
    }
}
fn schedule(world: World<'_>, pos: Pos, delay: u32) {
    if let Ok(ticks) = block_ticks::require() {
        ticks.schedule(world, pos, delay);
    }
}

// The native block roll remains intact; release escrowed stacks exactly once with it.
pub(crate) fn drops(drop: &NativeBlockDrop<'_>) -> Option<Vec<Vec<u8>>> {
    altar_states(drop.state)?;
    let nbt: Nbt = fastnbt::from_bytes(drop.block_entity?).ok()?;
    let mut stacks = vec![drop.stack.to_vec()];
    for key in [OFFER, PENDING, crate::deep_one_barter::REWARD] {
        if let Some(Value::Compound(item)) = nbt.get(key) {
            stacks.push(fastnbt::to_bytes(item).ok()?);
        }
    }
    if let Some(Value::Compound(claim)) = nbt.get(crate::deep_one_barter::CLAIM)
        && let Some(Value::Compound(item)) = claim.get("Offer")
    {
        stacks.push(fastnbt::to_bytes(item).ok()?);
    }
    (stacks.len() > 1).then_some(stacks)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn altar_click_direction_is_independent_of_the_incoming_item_on_withdrawal() {
        assert_eq!(decide(true, true, true, false), Click::Pass);
        assert_eq!(decide(false, true, false, false), Click::Deposit);
        assert_eq!(decide(false, true, true, false), Click::Withdraw);
        assert_eq!(decide(false, false, true, false), Click::Withdraw);
        assert_eq!(decide(false, false, false, true), Click::Pass);
        assert_eq!(decide(false, true, true, true), Click::Busy);
        assert_eq!(decide(false, true, false, true), Click::Deposit);
    }

    #[test]
    fn deposits_keep_the_exact_component_payload_and_split_only_one_item() {
        let source = fastnbt::nbt!({
            "id": "minecraft:paper",
            "count": 3i32,
            "components": { "minecraft:custom_data": { "Marker": 621 } },
        });
        let raw = fastnbt::to_bytes(&source).unwrap();
        let original: Nbt = fastnbt::from_bytes(&raw).unwrap();
        let (payment, hand) = split_one(&raw, 3).unwrap();
        let hand: Nbt = fastnbt::from_bytes(&hand).unwrap();
        assert_eq!(payment.get("components"), original.get("components"));
        assert_eq!(hand.get("components"), original.get("components"));
        assert_eq!(payment.get("count"), Some(&Value::Int(1)));
        assert_eq!(hand.get("count"), Some(&Value::Int(2)));
        assert!(split_one(&raw, 2).is_none());
    }
}
