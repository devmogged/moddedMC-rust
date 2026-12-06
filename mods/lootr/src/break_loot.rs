//! Settle private inventory and world drops through one journal decision.
use super::*;
use moddedmc_api::{
    Pos,
    block_output::{ArchiveEdit, BreakDecision, CellEdit, PlayerBreak},
};

pub(super) fn removal<'a>(
    runtime: Runtime,
    world: World<'_>,
    pos: Pos,
    snapshot: &'a EntitySnapshot,
) -> Option<CellEdit<'a>> {
    let replacement = if world.fluid_id(pos)?.as_str() == "minecraft:water" {
        "minecraft:water"
    } else {
        "minecraft:air"
    };
    Some(CellEdit {
        position: pos,
        state: snapshot.state,
        incarnation: snapshot.incarnation,
        expected: Some(&snapshot.nbt),
        replacement_state: runtime.api.content.state(replacement)?,
        replacement: None,
    })
}

pub(super) fn attempt(event: PlayerBreak<'_>) -> BreakDecision {
    let (Some(runtime), Some(config)) = (RUNTIME.get().copied(), POLICY.get()) else {
        return BreakDecision::Pass;
    };
    let enabled = if event.allowed {
        config.should_drop_player_loot && runtime.api.mobs.game_mode(event.player) != Some(1)
    } else {
        config.break_to_drop_loot && !event.sneaking
    };
    let Some(kind) = variants::kind(runtime.api.content, event.state) else {
        return BreakDecision::Pass;
    };
    if !enabled || kind.single_slot() {
        return BreakDecision::Pass;
    }
    settle(runtime, config, event, kind).unwrap_or(BreakDecision::Denied)
}

fn settle(
    runtime: Runtime,
    config: &lifecycle::Config,
    event: PlayerBreak<'_>,
    kind: variants::Variant,
) -> Option<BreakDecision> {
    let world = event.world;
    let pos = event.position;
    let dimension = world.dimension_id()?;
    let site = state::Site {
        dimension: dimension.into(),
        position: position(pos),
    };
    let guard = LOCK.lock().ok()?;
    if site_decaying(dimension, site.position) {
        return None;
    }
    let initial = world.entity_snapshot(pos)?;
    if initial.state != event.state {
        return None;
    }
    let data: ChestData = fastnbt::from_bytes(&initial.nbt).ok()?;
    if !data.protected() {
        return Some(BreakDecision::Pass);
    }
    let player = event.player.as_player()?;
    let owner = inventory_owner(runtime.api.mobs, event.player, config.team_loot)?;
    let (chest, incarnation) = chest_data(world, pos)?;
    let snapshot = world.entity_snapshot(pos)?;
    if snapshot.state != event.state
        || snapshot.incarnation != incarnation
        || snapshot.incarnation != initial.incarnation
    {
        return None;
    }
    let index = shards::shard_for(&chest.id)?;
    let key = runtime.keys[index];
    shards::load_or_init(&mut ShardStore { runtime, world }, index)?;
    let before = runtime.api.saved.read(&world, key)?;
    let mut shard = shards::Shard::decode(index, &before)?;
    if !shard.archive.bind_site(&chest.id, &site) {
        return None;
    }
    let first = !shard.archive.has_owner_claim(&chest.id, owner);
    let id = shard
        .archive
        .open_bounded(&chest.id, owner, SIZE, shards::MAX_ID, || {
            if chest.reference != 0 {
                chest.reference_slots()
            } else {
                runtime.api.loot.generate(
                    world,
                    &player,
                    chest.table.as_deref()?,
                    loot_seed(chest.seed, runtime.randomise_seed),
                    pos,
                    SIZE,
                )
            }
        })?;
    let record = shard.archive.get_mut(id, owner)?;
    if record
        .site
        .as_ref()
        .is_some_and(|previous| previous != &site)
    {
        return None;
    }
    record.site = Some(site.clone());
    let slots = record.slots();
    let mut drops = slots.iter().flatten().cloned().collect::<Vec<_>>();
    record.replace_if_matches(
        slots.iter().map(|stack| stack.as_deref()),
        (0..SIZE).map(|_| None),
    )?;
    if !event.allowed {
        shard.archive.mark_visual(&chest.id, owner, true);
    }
    let award = if first && !event.allowed {
        Some(progression::book(
            runtime,
            world,
            event.player,
            progression::container_trigger(kind),
            &mut shard,
        )?)
    } else {
        None
    };
    let replacement = shard.encode()?;
    if replacement == before {
        return Some(BreakDecision::Pass);
    }
    if runtime.api.saved.commit(&world, key, &before) != Some(true) {
        return None;
    }
    let edit = ArchiveEdit {
        key,
        expected: Some(&before),
        replacement: &replacement,
    };
    if event.allowed {
        let mut reservation = DecayReservation::reserve(dimension, site.position)?;
        drop(guard);
        if event.drop_block {
            let tool = moddedmc_api::equipment::require()
                .ok()?
                .living_held_stack(event.player, true)
                .unwrap_or_default();
            drops.extend(block_drops(runtime, world, pos, &snapshot, &tool)?);
        }
        let drops = drops.iter().map(Vec::as_slice).collect::<Vec<_>>();
        let cell = removal(runtime, world, pos, &snapshot)?;
        reservation.committed = runtime
            .api
            .block_outputs
            .break_drops_archive(world, cell, &drops, edit);
        return reservation.committed.then_some(BreakDecision::Committed);
    }
    let point = player.position();
    let drops = drops.iter().map(Vec::as_slice).collect::<Vec<_>>();
    runtime
        .api
        .archive_drops
        .spawn(
            world,
            [point.x, point.y, point.z],
            &drops,
            edit,
            Some((pos, &snapshot)),
        )
        .then_some(())?;
    if let Some(award) = award {
        award.committed();
    }
    drop(guard);
    if let Some(award) = award {
        award.project(runtime, event.player);
    }
    Some(BreakDecision::Denied)
}
