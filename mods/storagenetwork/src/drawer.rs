//! Direct Drawer extraction from the released 1.13.2 attack-start gesture.

use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

use moddedmc_api::{Pos, abi::SOUND_BLOCKS, effects, interaction::BlockAttackStart, mobs};

use crate::{OPERATIONS, RUNTIME, blocks, comparator, filter, graph, inventory, live};

const ID: &str = "storagenetwork:drawer";
const SWING_TICKS: i64 = 6;
const FORGET_AFTER: i64 = 200;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Swing {
    world: usize,
    site: Pos,
    incarnation: u64,
    player: [u8; 16],
}

static SWINGS: LazyLock<Mutex<HashMap<Swing, i64>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn ready(swings: &mut HashMap<Swing, i64>, key: Swing, now: i64) -> bool {
    swings.retain(|other, last| {
        other.world != key.world || (0..=FORGET_AFTER).contains(&now.saturating_sub(*last))
    });
    if swings
        .get(&key)
        .is_some_and(|last| now.saturating_sub(*last) < SWING_TICKS)
    {
        return false;
    }
    swings.insert(key, now);
    true
}

pub(crate) fn attack(ctx: &BlockAttackStart<'_>) -> bool {
    let Some(api) = RUNTIME.get().copied() else {
        return false;
    };
    if !blocks::kind(api.content, ctx.state).is_some_and(|(block, _)| block.id == ID) {
        return false;
    }
    let (Ok(mobs), Some(player)) = (mobs::require(), ctx.player.as_player()) else {
        return false;
    };
    let Some(mode @ 0..=2) = mobs.game_mode(ctx.player) else {
        return false;
    };
    let Some((policy, view)) = filter::load_snapshot(ctx.world, ctx.position, ID) else {
        return false;
    };
    let Some(imprint) = policy.patterns.first().filter(|_| view.state == ctx.state) else {
        return false;
    };
    // The released Drawer stops creative insta-break only when imprinted.
    // In survival/adventure the gesture does not replace the native mining path.
    let cancel = mode == 1;
    let (Some(owner), Some(now), Ok(_guard)) = (
        mobs.uuid(ctx.player),
        ctx.world.game_time(),
        OPERATIONS.try_lock(),
    ) else {
        return cancel;
    };
    let key = Swing {
        world: ctx.world.id(),
        site: ctx.position,
        incarnation: view.incarnation,
        player: owner,
    };
    if !SWINGS
        .lock()
        .is_ok_and(|mut swings| ready(&mut swings, key, now))
    {
        return cancel;
    }
    let Ok(network) = graph(api, ctx.world, ctx.position) else {
        return cancel;
    };
    let Some(entries) = inventory::linked_list(&live(api, ctx.world), &network) else {
        return cancel;
    };
    let Some(info) = api.stacks.info(&imprint.raw) else {
        return cancel;
    };
    let requested = if ctx.sneaking { info.max_count } else { 1 };
    let mut remaining = requested;
    // The Drawer starts with an item-ID matcher. Each provider then combines
    // only the exact components of its first eligible withdrawal. Preserve
    // those variants across providers instead of rewriting earlier items to
    // the final provider's components as the Java aggregate can do.
    let mut provider = None;
    let mut sample: Option<&crate::stack::Stack> = None;
    for entry in entries.iter().filter(|entry| entry.item.id == imprint.id) {
        let source = (entry.dimension, entry.endpoint);
        if provider != Some(source) {
            provider = Some(source);
            sample = None;
        }
        if sample.is_some_and(|first| !entry.item.same_item(first)) {
            continue;
        }
        if remaining == 0
            || !ctx.world.entity_snapshot(ctx.position).is_some_and(|live| {
                live.state == view.state
                    && live.incarnation == view.incarnation
                    && live.nbt == view.nbt
            })
        {
            break;
        }
        let delivered = inventory::deliver_entry(api, ctx.world, &player, entry, remaining);
        if delivered != 0 {
            sample.get_or_insert(&entry.item);
            remaining = remaining.saturating_sub(delivered);
            comparator::mark_root(&network.root);
        }
    }
    if remaining < requested
        && let Ok(effects) = effects::require()
    {
        effects.play_sound(
            ctx.world,
            [
                f64::from(ctx.position.x) + 0.5,
                f64::from(ctx.position.y) + 0.5,
                f64::from(ctx.position.z) + 0.5,
            ],
            "minecraft:entity.item.pickup",
            SOUND_BLOCKS,
            0.25,
            1.0,
        );
    }
    cancel
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cooldown_is_per_player_and_actual_drawer_incarnation() {
        let first = Swing {
            world: 1,
            site: Pos::default(),
            incarnation: 3,
            player: [1; 16],
        };
        let second = Swing {
            player: [2; 16],
            ..first
        };
        let replacement = Swing {
            incarnation: 4,
            ..first
        };
        let mut ticks = HashMap::new();
        assert!(ready(&mut ticks, first, 10));
        assert!(!ready(&mut ticks, first, 15));
        assert!(ready(&mut ticks, second, 15));
        assert!(ready(&mut ticks, replacement, 15));
        assert!(ready(&mut ticks, first, 16));
        assert!(ready(&mut ticks, first, 217));
        assert_eq!(ticks.len(), 1);
    }
}
