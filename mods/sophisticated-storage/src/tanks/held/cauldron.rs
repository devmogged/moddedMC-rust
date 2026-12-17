//! Vanilla cauldrons are fluid handlers without a block entity. Ask the
//! handler for the amount; derive only exact vanilla states from that quote.
use moddedmc_api::{
    Pos, block_output::CellEdit, fluid_world, interaction::PreUseRay, multi_entity_cas,
    services::fluid_handlers,
};

use super::{API, BUCKET, Compound, carried_stack, columns, encode, fluid_effects, mode};

const EMPTY: &str = "minecraft:cauldron";
const WATER: &str = "minecraft:water";
const LAVA: &str = "minecraft:lava";
const WATER_LEVELS: [(&str, u32); 4] = [
    (EMPTY, 0),
    ("minecraft:water_cauldron[level=1]", 333),
    ("minecraft:water_cauldron[level=2]", 666),
    ("minecraft:water_cauldron[level=3]", BUCKET),
];
const LAVA_LEVELS: [(&str, u32); 2] = [(EMPTY, 0), ("minecraft:lava_cauldron", BUCKET)];

fn resource(selector: &str, carried: &str) -> Option<&'static str> {
    if selector == EMPTY {
        return match carried {
            WATER => Some(WATER),
            LAVA => Some(LAVA),
            _ => None,
        };
    }
    if WATER_LEVELS.iter().any(|(s, _)| *s == selector) {
        Some(WATER)
    } else if selector == LAVA_LEVELS[1].0 {
        Some(LAVA)
    } else {
        None
    }
}

fn transition(
    selector: &str,
    fluid: &str,
    insert: bool,
    limit: u32,
    moved: u32,
) -> Option<&'static str> {
    if moved == 0 || moved > limit || moved > BUCKET {
        return None;
    }
    let levels = match fluid {
        WATER => &WATER_LEVELS[..],
        LAVA => &LAVA_LEVELS[..],
        _ => return None,
    };
    let (_, before) = levels.iter().find(|(s, _)| *s == selector)?;
    let after = if insert {
        before.checked_add(moved)?
    } else {
        before.checked_sub(moved)?
    };
    levels
        .iter()
        .find(|(_, amount)| *amount == after)
        .map(|&(s, _)| s)
}

/// A rejected cauldron exchange still consumes the click. It must never fall
/// through to world placement or Nether evaporation beside the cauldron.
pub(super) fn transfer(ctx: &PreUseRay<'_>, held: &Compound, (pos, face): (Pos, u8)) -> Option<()> {
    let content = API.get()?.content;
    let cell = fluid_world::require().ok()?.inspect(ctx.world, pos)?;
    let selector = content.describe_state(cell.state)?;
    let existing = resource(&selector, "");
    if selector != EMPTY && existing.is_none() {
        return None;
    }
    let apply = || -> Option<()> {
        if ctx.world.block_entity(pos).is_some() {
            return None;
        }
        let (one, mut carried) = carried_stack(held)?;
        let fluid = existing.or_else(|| resource(&selector, &carried.fluid))?;
        let insert = mode(held) == 2;
        if (carried.amount != 0 && carried.fluid != fluid) || (!insert && selector == EMPTY) {
            return None;
        }
        let limit = BUCKET.min(if insert {
            carried.amount
        } else {
            carried.capacity.saturating_sub(carried.amount)
        });
        let handlers = fluid_handlers::require().ok()?;
        // Simulation only: an independent fluid commit would duplicate or
        // destroy liquid if the hand edit failed or the server stopped.
        let moved = if insert {
            handlers.insert(ctx.world, pos, face, fluid, limit, true)
        } else {
            handlers.extract(ctx.world, pos, face, fluid, limit, true)
        };
        let replacement_state =
            content.state(transition(&selector, fluid, insert, limit, moved)?)?;
        if carried.exchange(fluid, moved, !insert) != moved {
            return None;
        }
        let next = encode(one, carried)?;
        let edit = CellEdit {
            position: pos,
            state: cell.state,
            replacement_state,
            incarnation: 0,
            expected: None,
            replacement: None,
        };
        let hand = if ctx.main_hand {
            ctx.player.player_selected_slot()?
        } else {
            40
        };
        let cas = multi_entity_cas::require_player_cells().ok()?;
        let result = next.as_slice();
        if columns::settle_hand(
            ctx.player,
            hand,
            ctx.stack_nbt,
            held,
            result,
            false,
            |slots, spill| {
                let drops = if spill {
                    std::slice::from_ref(&result)
                } else {
                    &[]
                };
                Some(cas.compare(ctx.world, ctx.player, slots, &[edit], drops))
            },
        )? {
            ctx.world.update_comparator_output(pos);
            fluid_effects(ctx.world, pos, Some(ctx.player.id()), fluid, insert);
        }
        Some(())
    };
    let _ = apply();
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_quotes_cover_every_pair_including_the_334_mb_top_step() {
        for (fluid, levels) in [(WATER, &WATER_LEVELS[..]), (LAVA, &LAVA_LEVELS[..])] {
            for &(source, before) in levels {
                for &(target, after) in levels {
                    if before == after {
                        continue;
                    }
                    let moved = before.abs_diff(after);
                    assert_eq!(resource(source, fluid), Some(fluid));
                    assert_eq!(
                        transition(source, fluid, before < after, moved, moved),
                        Some(target)
                    );
                    assert_eq!(
                        transition(source, fluid, before < after, moved - 1, moved),
                        None
                    );
                }
            }
        }
    }

    #[test]
    fn no_rounding_or_cross_fluid_substitution() {
        assert_eq!(transition(WATER_LEVELS[2].0, WATER, true, 1000, 333), None);
        assert_eq!(transition(WATER_LEVELS[2].0, LAVA, false, 1000, 666), None);
        assert_eq!(transition(EMPTY, LAVA, true, 1000, 999), None);
        assert_eq!(transition(EMPTY, WATER, true, 1000, 0), None);
        assert_eq!(resource(EMPTY, "minecraft:milk"), None);
        assert_eq!(
            resource("minecraft:powder_snow_cauldron[level=1]", WATER),
            None
        );
    }
}
