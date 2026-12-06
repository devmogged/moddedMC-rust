//! Moving private inventories use the native UUID rather than a block position.
use super::*;
use moddedmc_api::private_container::{CartSettlement, Event, Family, Phase};
use serde::{Deserialize, Serialize};

const PROVIDER: &str = "lootr";

#[derive(Deserialize)]
struct CartSource {
    #[serde(rename = "LootTable")]
    table: String,
    #[serde(rename = "LootTableSeed", default)]
    seed: i64,
}

#[derive(Deserialize)]
struct FrameSource {
    #[serde(rename = "Item")]
    item: std::collections::HashMap<String, fastnbt::Value>,
}

fn frame_stack(runtime: Runtime, source: &[u8]) -> Option<(String, Vec<u8>)> {
    let source: FrameSource = fastnbt::from_bytes(source).ok()?;
    let Some(fastnbt::Value::String(id)) = source.item.get("id") else {
        return None;
    };
    let item = if id.contains(':') {
        id.clone()
    } else {
        format!("minecraft:{id}")
    };
    let stack = fastnbt::to_bytes(&source.item).ok()?;
    let info = runtime.api.stacks.info(&stack)?;
    (info.count == 1 && info.max_count >= 1).then_some((item, stack))
}

#[derive(Serialize, Deserialize)]
pub(super) struct View {
    native: state::NativeSite,
    runtime_id: i32,
    team_owner: Option<String>,
    #[serde(default)]
    expires_at: Option<i64>,
}

fn native_site(uuid: [u8; 16], family: Family) -> state::NativeSite {
    state::NativeSite {
        uuid: owner_hex(uuid),
        family: match family {
            Family::Cart => "cart",
            Family::Frame => "frame",
        }
        .to_owned(),
    }
}

fn decode_uuid(id: &str) -> Option<[u8; 16]> {
    state::valid_id(id).then_some(())?;
    Some(u128::from_str_radix(id, 16).ok()?.to_be_bytes())
}

fn reachable(player: &Player<'_>, world: World<'_>, target: Entity<'_>) -> bool {
    if world.dimension_id() != Some(player.dimension()) {
        return false;
    }
    let Some(view) = target.view() else {
        return false;
    };
    let position = player.position();
    let squared = (view.position[0] - position.x).powi(2)
        + (view.position[1] - position.y).powi(2)
        + (view.position[2] - position.z).powi(2);
    squared.is_finite() && squared <= 64.0
}

fn with_cart<T>(
    runtime: Runtime,
    world: World<'_>,
    native: &state::NativeSite,
    visit: impl FnOnce(World<'_>, Entity<'_>) -> T,
) -> Option<T> {
    if native.family != "cart" {
        return None;
    }
    let uuid = decode_uuid(&native.uuid)?;
    entities::require()
        .ok()?
        .with_entity_uuid(world, uuid, |actual, entity| {
            let (family, _) = runtime.api.private_containers.inspect(entity, PROVIDER)?;
            (family == Family::Cart).then(|| visit(actual, entity))
        })
        .flatten()
}

pub(super) fn valid(view: Validity<'_>, context: &View) -> bool {
    let Some(runtime) = RUNTIME.get().copied() else {
        return false;
    };
    if context
        .expires_at
        .is_some_and(|expires| clock(view.world).is_none_or(|now| now >= expires))
    {
        return false;
    }
    if let Some(owner) = &context.team_owner
        && view
            .player
            .with_entity_context(|_, entity| {
                inventory_owner(runtime.api.mobs, entity, true).map(owner_hex)
            })
            .flatten()
            .as_ref()
            != Some(owner)
    {
        return false;
    }
    with_cart(runtime, view.world, &context.native, |actual, entity| {
        entity.id() == context.runtime_id && reachable(&view.player, actual, entity)
    }) == Some(true)
}

pub(super) fn valid_change(
    runtime: Runtime,
    world: World<'_>,
    player_uuid: [u8; 16],
    native: &state::NativeSite,
) -> bool {
    entities::require()
        .ok()
        .and_then(|entities| {
            entities.with_entity_uuid(world, player_uuid, |_, actor| {
                let player = actor.as_player()?;
                if runtime.api.mobs.game_mode(actor)? == 3 {
                    return Some(false);
                }
                with_cart(runtime, world, native, |actual, entity| {
                    reachable(&player, actual, entity)
                })
            })
        })
        .flatten()
        == Some(true)
}

fn protected_entity(tags: Tags, entity: Entity<'_>) -> bool {
    let kind = entity.type_id();
    let kind = kind.strip_prefix("minecraft:").unwrap_or(kind);
    if tags.contains("entity_type", "lootr:enable_break", kind) {
        return false;
    }
    tags.values("entity_type", "lootr:prevent_break")
        .is_none_or(|protected| {
            protected
                .iter()
                .any(|id| id.strip_prefix("minecraft:").unwrap_or(id) == kind)
        })
}

pub(super) fn event(event: Event<'_>) -> bool {
    let (Some(runtime), Some(policy)) = (RUNTIME.get().copied(), POLICY.get()) else {
        return false;
    };
    match (event.phase, event.family) {
        (Phase::Propose, Family::Cart) => {
            let kind = event.entity.type_id();
            !policy.disable_conversion
                && runtime
                    .api
                    .tags
                    .contains("entity_type", "lootr:convert/entities", kind)
                && !runtime
                    .api
                    .tags
                    .contains("entity_type", "lootr:blacklist", kind)
                && event
                    .world
                    .dimension_id()
                    .is_some_and(|dimension| !policy.restrictions.dimension_blocked(dimension))
                && fastnbt::from_bytes::<CartSource>(event.nbt).is_ok_and(|source| {
                    !source.table.is_empty() && !policy.restrictions.table_blocked(&source.table)
                })
        }
        (Phase::Use, Family::Cart) => open_cart(runtime, policy, event).is_some(),
        (Phase::Tick, Family::Cart) => tick_cart(runtime, policy, &event).is_some(),
        (Phase::Damage, Family::Cart) => allow_cart_hit(runtime, policy, &event),
        (Phase::Break, Family::Cart) => {
            let creative = event
                .player
                .is_some_and(|player| runtime.api.mobs.game_mode(player) == Some(1));
            settle_cart_break(
                runtime,
                policy,
                &event,
                if creative {
                    CartSettlement::Remove
                } else {
                    CartSettlement::Destroy
                },
                policy.should_drop_player_loot && !creative,
            );
            // Even a rejected settlement leaves the vanilla destruction path vetoed.
            false
        }
        (Phase::EndShip, Family::Frame) => {
            !policy.disable_conversion
                && policy.convert_elytras_to_item_frames
                && frame_stack(runtime, event.nbt)
                    .is_some_and(|(item, _)| item == "minecraft:elytra")
        }
        (Phase::SelfSupport, Family::Frame) => policy.item_frames_self_support,
        (Phase::Propose, Family::Frame) => {
            !policy.disable_conversion
                && ((event.structure && policy.convert_structure_item_frames)
                    || event
                        .entity
                        .has_scoreboard_tag("lootr:lootr_can_convert_item_frame"))
                && runtime.api.tags.contains(
                    "entity_type",
                    "lootr:convert/item_frames",
                    event.entity.type_id(),
                )
                && event
                    .world
                    .dimension_id()
                    .is_some_and(|dimension| !policy.restrictions.dimension_blocked(dimension))
                && frame_stack(runtime, event.nbt).is_some_and(|(item, _)| {
                    !runtime
                        .api
                        .tags
                        .contains("item", "lootr:convert/item_frame_blacklist", &item)
                })
        }
        (Phase::View, Family::Frame) => frame_visible(runtime, policy, &event).unwrap_or(false),
        (Phase::Use, Family::Frame) => {
            !event.held_item && frame_visible(runtime, policy, &event).unwrap_or(false)
        }
        (Phase::Damage, Family::Frame) => {
            let protected = protected_entity(runtime.api.tags, event.entity);
            let Some(actor) = event.player else {
                return !protected;
            };
            let Some(player) = actor.as_player() else {
                return !protected;
            };
            let Some(mode) = runtime.api.mobs.game_mode(actor) else {
                return false;
            };
            if mode == 3 || !reachable(&player, event.world, event.entity) {
                return false;
            }
            let forced = can_destroy_or_break(policy, actor);
            if event.sneaking && (forced || policy.break_mode.permits(true, mode == 1, true)) {
                return true;
            }
            claim_frame(runtime, policy, event);
            forced || !protected
        }
        _ => false,
    }
}

fn frame_visible(runtime: Runtime, policy: &lifecycle::Config, event: &Event<'_>) -> Option<bool> {
    let owner = inventory_owner(runtime.api.mobs, event.player?, policy.team_loot)?;
    let container = native_site(event.uuid, Family::Frame).container();
    let index = shards::shard_for(&container)?;
    let _guard = LOCK.lock().ok()?;
    let store = ShardStore {
        runtime,
        world: event.world,
    };
    Some(!shards::native_claimed(&store, index, &container, owner)?)
}

fn claim_frame(runtime: Runtime, policy: &lifecycle::Config, event: Event<'_>) -> Option<()> {
    let actor = event.player?;
    let owner = inventory_owner(runtime.api.mobs, actor, policy.team_loot)?;
    let (_, stack) = frame_stack(runtime, event.nbt)?;
    let native = native_site(event.uuid, Family::Frame);
    let container = native.container();
    let index = shards::shard_for(&container)?;
    let world = event.world;
    let guard = LOCK.lock().ok()?;
    let mut store = ShardStore { runtime, world };
    shards::load_or_init(&mut store, index)?;
    let before = runtime.api.saved.read(&world, runtime.keys[index])?;
    let mut shard = shards::Shard::decode(index, &before)?;
    if shard.archive.has_owner_claim(&container, owner) {
        return None;
    }
    let id = shard
        .archive
        .open_native(&native, owner, shards::MAX_ID, || {
            Some(vec![Some(stack.clone())])
        })?;
    shard.archive.get_mut(id, owner)?.replace_if_matches(
        std::iter::once(Some(stack.as_slice())),
        std::iter::once(None),
    )?;
    shard.archive.mark_visual(&container, owner, true);
    let award = progression::book(runtime, world, actor, "lootr:item_frame_looted", &mut shard)?;
    let replacement = shard.encode()?;
    if runtime
        .api
        .saved
        .commit(&world, runtime.keys[index], &before)
        != Some(true)
    {
        return None;
    }
    runtime
        .api
        .private_containers
        .claim_drops(
            event.entity,
            PROVIDER,
            event.nbt,
            &[stack.as_slice()],
            moddedmc_api::block_output::ArchiveEdit {
                key: runtime.keys[index],
                expected: Some(&before),
                replacement: &replacement,
            },
        )
        .then_some(())?;
    award.committed();
    drop(guard);
    award.project(runtime, actor);
    Some(())
}

fn allow_cart_hit(runtime: Runtime, policy: &lifecycle::Config, event: &Event<'_>) -> bool {
    if !protected_entity(runtime.api.tags, event.entity) {
        return true;
    }
    let Some(actor) = event.player else {
        return false;
    };
    if can_destroy_or_break(policy, actor) {
        return true;
    }
    let creative = runtime.api.mobs.game_mode(actor) == Some(1);
    let dump = policy.break_to_drop_loot && !event.sneaking;
    if dump && settle_cart_break(runtime, policy, event, CartSettlement::Keep, true).is_none() {
        return false;
    }
    let allow = policy.break_mode.permits(true, creative, event.sneaking);
    if !allow
        && !dump
        && let Some(player) = actor.as_player()
    {
        notifications::break_denied(runtime.api.status, player, policy, creative);
    }
    allow
}

fn cart_pos(event: &Event<'_>) -> Option<moddedmc_api::Pos> {
    let [x, y, z] = event.entity.view()?.position;
    Some(moddedmc_api::Pos {
        x: x.floor() as i32,
        y: y.floor() as i32,
        z: z.floor() as i32,
    })
}

fn cart_slots(
    runtime: Runtime,
    world: World<'_>,
    player: &Player<'_>,
    pos: moddedmc_api::Pos,
    source: &CartSource,
) -> Option<Vec<Option<Vec<u8>>>> {
    let slots = runtime.api.loot.generate(
        world,
        player,
        &source.table,
        loot_seed(source.seed, runtime.randomise_seed),
        pos,
        SIZE,
    )?;
    slots
        .iter()
        .flatten()
        .all(|stack| {
            runtime
                .api
                .stacks
                .info(stack)
                .is_some_and(|info| info.count > 0 && info.count <= info.max_count)
        })
        .then_some(slots)
}

fn commit_cart(
    runtime: Runtime,
    event: &Event<'_>,
    index: usize,
    before: &[u8],
    shard: &shards::Shard,
    mode: CartSettlement,
    stacks: &[&[u8]],
) -> Option<()> {
    let replacement = shard.encode()?;
    if matches!(mode, CartSettlement::Keep) && stacks.is_empty() && replacement == before {
        return Some(());
    }
    (runtime
        .api
        .saved
        .commit(&event.world, runtime.keys[index], before)
        == Some(true))
    .then_some(())?;
    runtime
        .api
        .private_containers
        .settle_cart(
            event.entity,
            PROVIDER,
            event.nbt,
            mode,
            stacks,
            moddedmc_api::block_output::ArchiveEdit {
                key: runtime.keys[index],
                expected: Some(before),
                replacement: &replacement,
            },
        )
        .then_some(())
}

fn decay_cart(
    runtime: Runtime,
    policy: &lifecycle::Config,
    event: &Event<'_>,
    container: &str,
    index: usize,
    before: &[u8],
    mut shard: shards::Shard,
) -> Option<()> {
    shard.archive.retire_native(container, shards::MAX_ID)?;
    let mode = if policy.replace_when_decayed {
        CartSettlement::Replace
    } else {
        CartSettlement::Remove
    };
    commit_cart(runtime, event, index, before, &shard, mode, &[])
}

fn tick_cart(runtime: Runtime, policy: &lifecycle::Config, event: &Event<'_>) -> Option<()> {
    if ![&policy.decay, &policy.refresh]
        .into_iter()
        .any(|p| p.perform_while_ticking || p.start_while_ticking)
    {
        return Some(());
    }
    let container = native_site(event.uuid, Family::Cart).container();
    let index = shards::shard_for(&container)?;
    let world = event.world;
    let now = clock(world)?;
    let _guard = LOCK.lock().ok()?;
    let before = runtime.api.saved.read(&world, runtime.keys[index])?;
    let mut shard = shards::Shard::decode(index, &before)?;
    let mut schedule = shard.archive.native_schedule(&container);
    let action = schedule.due(policy, now, true);
    if action == lifecycle::Action::Decay {
        return decay_cart(runtime, policy, event, &container, index, &before, shard);
    }
    if action == lifecycle::Action::Refresh {
        shard.archive.refresh(&container);
        schedule.refresh_at = None;
    } else if shard.archive.has_claims(&container)
        && (policy.refresh.start_while_ticking || policy.decay.start_while_ticking)
    {
        let source: CartSource = fastnbt::from_bytes(event.nbt).ok()?;
        let pos = cart_pos(event)?;
        if !schedule.begin(
            policy,
            now,
            Some(&source.table),
            world.dimension_id()?,
            true,
            structure_policies(runtime.api.tags, world, pos, policy),
        ) {
            return Some(());
        }
    } else {
        return Some(());
    }
    shard.archive.set_native_schedule(&container, &schedule);
    (runtime
        .api
        .saved
        .commit(&world, runtime.keys[index], &shard.encode()?)
        == Some(true))
    .then_some(())
}

fn settle_cart_break(
    runtime: Runtime,
    policy: &lifecycle::Config,
    event: &Event<'_>,
    mode: CartSettlement,
    collect: bool,
) -> Option<()> {
    let world = event.world;
    let native = native_site(event.uuid, Family::Cart);
    let container = native.container();
    let index = shards::shard_for(&container)?;
    let guard = LOCK.lock().ok()?;
    let mut store = ShardStore { runtime, world };
    shards::load_or_init(&mut store, index)?;
    let before = runtime.api.saved.read(&world, runtime.keys[index])?;
    let mut shard = shards::Shard::decode(index, &before)?;
    let mut stacks = Vec::new();
    let mut progression = None;
    if collect && let Some(actor) = event.player {
        let player = actor.as_player()?;
        let owner = inventory_owner(runtime.api.mobs, actor, policy.team_loot)?;
        let first = !shard.archive.has_owner_claim(&container, owner);
        let source: CartSource = fastnbt::from_bytes(event.nbt).ok()?;
        let pos = cart_pos(event)?;
        let id = shard
            .archive
            .open_native(&native, owner, shards::MAX_ID, || {
                cart_slots(runtime, world, &player, pos, &source)
            })?;
        let record = shard.archive.get_mut(id, owner)?;
        let slots = record.slots();
        stacks.extend(slots.iter().flatten().cloned());
        record.replace_if_matches(
            slots.iter().map(Option::as_deref),
            std::iter::repeat_n(None, SIZE),
        )?;
        if first && matches!(mode, CartSettlement::Keep) {
            progression = Some((
                actor,
                progression::book(runtime, world, actor, "lootr:cart_opened", &mut shard)?,
            ));
        }
    }
    if !matches!(mode, CartSettlement::Keep) {
        shard.archive.retire_native(&container, shards::MAX_ID)?;
    }
    let stacks: Vec<_> = stacks.iter().map(Vec::as_slice).collect();
    commit_cart(runtime, event, index, &before, &shard, mode, &stacks)?;
    if let Some((actor, award)) = progression {
        award.committed();
        drop(guard);
        award.project(runtime, actor);
    }
    Some(())
}

fn open_cart(runtime: Runtime, policy: &lifecycle::Config, event: Event<'_>) -> Option<()> {
    let actor = event.player?;
    let player = actor.as_player()?;
    if runtime.api.mobs.game_mode(actor)? == 3 || !reachable(&player, event.world, event.entity) {
        return None;
    }
    let source: CartSource = fastnbt::from_bytes(event.nbt).ok()?;
    let native = native_site(event.uuid, Family::Cart);
    let container = native.container();
    let index = shards::shard_for(&container)?;
    let owner = inventory_owner(runtime.api.mobs, actor, policy.team_loot)?;
    let pos = cart_pos(&event)?;
    let world = event.world;
    let now = clock(world)?;
    let dimension = world.dimension_id()?;
    let (id, award, expires_at, statuses) = {
        let guard = LOCK.lock().ok()?;
        let mut store = ShardStore { runtime, world };
        shards::load_or_init(&mut store, index)?;
        let before = runtime.api.saved.read(&world, runtime.keys[index])?;
        let mut shard = shards::Shard::decode(index, &before)?;
        if event.sneaking {
            if shard.archive.mark_visual(&container, owner, false) {
                runtime
                    .api
                    .saved
                    .write(&world, runtime.keys[index], &shard.encode()?)
                    .then_some(())?;
            }
            return Some(());
        }
        let previous_schedule = shard.archive.native_schedule(&container);
        let action = previous_schedule.due(policy, now, false);
        if action == lifecycle::Action::Decay {
            decay_cart(runtime, policy, &event, &container, index, &before, shard)?;
            notifications::send(
                runtime.api.status,
                player,
                policy,
                &[notifications::Status::DecayComplete],
            );
            return Some(());
        }
        let mut schedule = previous_schedule.clone();
        if action == lifecycle::Action::Refresh {
            shard.archive.refresh(&container);
            schedule.refresh_at = None;
        }
        let first = !shard.archive.has_owner_claim(&container, owner);
        let mut table_failure = None;
        let Some(id) = shard
            .archive
            .open_native(&native, owner, shards::MAX_ID, || {
                let slots = roll_private_loot(
                    runtime,
                    world,
                    &player,
                    &source.table,
                    source.seed,
                    pos,
                    SIZE,
                )
                .map_err(|failure| table_failure = Some(failure))
                .ok()?;
                slots
                    .iter()
                    .flatten()
                    .all(|stack| {
                        runtime
                            .api
                            .stacks
                            .info(stack)
                            .is_some_and(|info| info.count > 0 && info.count <= info.max_count)
                    })
                    .then_some(slots)
            })
        else {
            drop(guard);
            if let Some(failure) = table_failure {
                report_loot_failure(&player, dimension, pos, &source.table, failure);
            }
            return None;
        };
        shard.archive.mark_visual(&container, owner, true);
        schedule.begin(
            policy,
            now,
            Some(&source.table),
            dimension,
            false,
            structure_policies(runtime.api.tags, world, pos, policy),
        );
        shard.archive.set_native_schedule(&container, &schedule);
        let expires_at = schedule.active_menu_deadline(policy);
        let statuses = notifications::transition(&previous_schedule, &schedule, action, now);
        let award = if first {
            Some(progression::book(
                runtime,
                world,
                actor,
                "lootr:cart_opened",
                &mut shard,
            )?)
        } else {
            None
        };
        let bytes = shard.encode()?;
        if bytes != before
            && runtime
                .api
                .saved
                .commit(&world, runtime.keys[index], &bytes)
                != Some(true)
        {
            return None;
        }
        if let Some(award) = award {
            award.committed();
        }
        (id, award, expires_at, statuses)
    };
    if let Some(award) = award {
        award.project(runtime, actor);
    }
    let context = fastnbt::to_bytes(&View {
        native: native.clone(),
        runtime_id: event.entity_id,
        team_owner: policy.team_loot.then(|| owner_hex(owner)),
        expires_at,
    })
    .ok()?;
    notifications::send(runtime.api.status, player, policy, &statuses);
    let inventory = shards::menu_id(index, id)?;
    runtime
        .api
        .menus
        .open(
            &player,
            runtime.menu,
            inventory,
            "Lootr Minecart",
            ValiditySlots {
                world,
                access: &[Access {
                    take: true,
                    insert: true,
                }; SIZE],
                context: &context,
            },
            || {
                let _guard = LOCK.lock().ok()?;
                let shard = archive(runtime, world, index)?;
                let record = shard.archive.get(id, owner)?;
                (record.native.as_ref() == Some(&native)).then(|| record.slots())
            },
        )
        .then_some(())?;
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cart_refresh_deadline_survives_reload_and_advances_claim_id() {
        let native = native_site([2; 16], Family::Cart);
        let container = native.container();
        let mut archive = state::Archive::default();
        let slots = || Some(vec![None; SIZE]);
        let original = archive.open_native(&native, [1; 16], 100, slots).unwrap();
        archive.set_native_schedule(
            &container,
            &lifecycle::Schedule {
                refresh_at: Some(100),
                decay_at: Some(200),
            },
        );
        let bytes = fastnbt::to_bytes(&archive).unwrap();
        let mut restored: state::Archive = fastnbt::from_bytes(&bytes).unwrap();
        assert!(restored.validate());
        let policy = lifecycle::Config::default();
        assert_eq!(restored.native_schedule(&container).refresh_at, Some(100));
        assert!(!restored.claim_due(&container, &policy, 99));
        assert!(restored.claim_due(&container, &policy, 100));
        assert_eq!(restored.refresh(&container), 1);
        assert!(restored.get(original, [1; 16]).is_none());
        assert!(restored.open_native(&native, [1; 16], 100, slots).unwrap() > original);
        assert_eq!(restored.native_schedule(&container).refresh_at, None);
        assert_eq!(restored.native_schedule(&container).decay_at, Some(200));
        restored.retire_native(&container, 100).unwrap();
        assert!(!restored.has_claims(&container));
        assert_eq!(restored.native_schedule(&container).decay_at, None);
    }

    #[test]
    fn native_uuid_is_stable_and_family_separated() {
        let cart = native_site([7; 16], Family::Cart);
        let frame = native_site([7; 16], Family::Frame);
        assert_eq!(decode_uuid(&cart.uuid), Some([7; 16]));
        assert_ne!(cart.container(), frame.container());
        let mut archive = state::Archive::default();
        let first = archive
            .open_native(&cart, [1; 16], 99, || Some(vec![None; SIZE]))
            .unwrap();
        assert_eq!(
            archive.open_native(&cart, [1; 16], 99, || panic!("reopen rerolled loot")),
            Some(first)
        );
        assert_ne!(
            archive.open_native(&cart, [2; 16], 99, || Some(vec![None; SIZE])),
            Some(first)
        );
        assert!(archive.validate());
        assert!(!archive.bind_site(
            &cart.container(),
            &state::Site {
                dimension: "minecraft:overworld".into(),
                position: [0, 64, 0]
            }
        ));
        let bytes = fastnbt::to_bytes(&archive).unwrap();
        let restored: state::Archive = fastnbt::from_bytes(&bytes).unwrap();
        assert!(restored.validate());
        assert_eq!(
            restored.get(first, [1; 16]).unwrap().native.as_ref(),
            Some(&cart)
        );
    }
}
