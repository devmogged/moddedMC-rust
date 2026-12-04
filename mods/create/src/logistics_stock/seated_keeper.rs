//! StockTickerInteractionHandler: an actual seated living entity with exactly
//! one workstation at its feet or one block higher acts as the keeper.
use super::{interact_keeper, is_ticker, read, shift, ticker_snapshot};
use moddedmc_api::{
    Pos,
    entities::ENTITY_LIVING,
    interaction::{UseMob, UseResult},
};

pub(crate) fn use_seated_keeper(ctx: &mut UseMob<'_>) -> UseResult {
    let (Some(player), Some(target)) = (ctx.player, ctx.mob) else {
        return UseResult::Pass;
    };
    if !player.may_build() || !crate::seat::has_seat_root(ctx.world, target) {
        return UseResult::Pass;
    }
    let Some(view) = target.view().filter(|v| v.kind & ENTITY_LIVING != 0) else {
        return UseResult::Pass;
    };
    let [x, y, z] = view.position.map(|v| v.floor() as i32);
    let feet = Pos { x, y, z };
    let mut stations = (2..6)
        .flat_map(|side| {
            let adjacent = shift(feet, side);
            [adjacent, shift(adjacent, 1)]
        })
        .filter(|&pos| is_ticker(read(ctx.world, pos)));
    let Some(pos) = stations.next() else {
        return UseResult::Pass;
    };
    if stations.next().is_some() {
        return UseResult::Pass;
    }
    let Some((before, fields)) = ticker_snapshot(ctx.world, pos) else {
        return UseResult::Pass;
    };
    if interact_keeper(ctx.world, pos, player, &before, &fields).is_some() {
        UseResult::Success
    } else {
        UseResult::Pass
    }
}
