//! Moving private inventories use the native UUID rather than a block position.
use super::*;
use moddedmc_api::private_container::{Event, Family, Phase};
use serde::{Deserialize, Serialize};

const PROVIDER: &str = "lootr";

#[derive(Deserialize)]
struct CartSource {
    #[serde(rename = "LootTable")]
    table: String,
    #[serde(rename = "LootTableSeed", default)]
    seed: i64,
}

#[derive(Serialize, Deserialize)]
pub(super) struct View {
    native: state::NativeSite,
    runtime_id: i32,
    team_owner: Option<String>,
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
    if let Some(owner) = &context.team_owner {
        if view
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

pub(super) fn event(event: Event<'_>) -> bool {
    let (Some(runtime), Some(policy)) = (RUNTIME.get().copied(), POLICY.get()) else {
        return false;
    };
    match (event.phase, event.family) {
        (Phase::Propose, Family::Cart) => {
            !policy.disable_conversion
                && event
                    .world
                    .dimension_id()
                    .is_some_and(|dimension| !policy.restrictions.dimension_blocked(dimension))
                && fastnbt::from_bytes::<CartSource>(event.nbt).is_ok_and(|source| {
                    !source.table.is_empty() && !policy.restrictions.table_blocked(&source.table)
                })
        }
        (Phase::Use, Family::Cart) => open_cart(runtime, policy, event).is_some(),
        (Phase::Damage, Family::Cart) => {
            // A private cart never spills its reference table. Honor the
            // configured break policy; missing players cannot bypass it.
            let Some(player) = event.player else {
                return false;
            };
            let creative = runtime.api.mobs.game_mode(player) == Some(1);
            policy.break_mode.permits(true, creative, event.sneaking)
        }
        // Frame conversion is enabled only when a source-guarded drop
        // transaction is available. The shared authority belongs to the host.
        _ => false,
    }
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
    let view = event.entity.view()?;
    let pos = moddedmc_api::Pos {
        x: view.position[0].floor() as i32,
        y: view.position[1].floor() as i32,
        z: view.position[2].floor() as i32,
    };
    let context = fastnbt::to_bytes(&View {
        native: native.clone(),
        runtime_id: event.entity_id,
        team_owner: policy.team_loot.then(|| owner_hex(owner)),
    })
    .ok()?;
    let world = event.world;
    let (id, first) = {
        let _guard = LOCK.lock().ok()?;
        let mut store = ShardStore { runtime, world };
        let mut shard = shards::load_or_init(&mut store, index)?;
        let before = shard.encode()?;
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
        let first = !shard.archive.has_owner_claim(&container, owner);
        let id = shard
            .archive
            .open_native(&native, owner, shards::MAX_ID, || {
                let slots = runtime.api.loot.generate(
                    world,
                    &player,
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
            })?;
        shard.archive.mark_visual(&container, owner, true);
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
        (id, first)
    };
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
    if first {
        progression::opened_trigger(runtime, world, actor, "lootr:cart_opened");
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
