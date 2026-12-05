use fastnbt::Value;
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, Pos, RegistrationError, Registry,
    content::{
        self, Block, State, World, WorldExtension,
        loaded_worlds::{self, ScopedEntitySnapshot},
    },
    entities::{self, EntitiesExtension, Entity},
    multi_entity_cas::{self, DimensionParticipant},
    player_transactions::SlotEdit,
};
use std::{
    collections::HashMap,
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

const BLOCK: &str = "dimension_cas_probe:ledger";
const OVERWORLD: &str = "minecraft:overworld";
const NETHER: &str = "minecraft:the_nether";
const POS: Pos = Pos {
    x: 1600,
    y: 100,
    z: 1600,
};
const NAME: &str = "Dimension Diamond";
static PENDING: AtomicU64 = AtomicU64::new(0);
static CAPTURED: Mutex<Option<ScopedEntitySnapshot>> = Mutex::new(None);
type Tag = HashMap<String, Value>;

fn stack(count: i32) -> Tag {
    Tag::from([
        ("id".into(), Value::String("minecraft:diamond".into())),
        ("count".into(), Value::Int(count)),
        (
            "components".into(),
            Value::Compound(Tag::from([(
                "minecraft:custom_name".into(),
                Value::String(NAME.into()),
            )])),
        ),
    ])
}

fn count(tag: &Tag) -> Option<i32> {
    let Value::Int(count) = tag.get("count")? else {
        return None;
    };
    ((1..=64).contains(count) && *tag == stack(*count)).then_some(*count)
}

fn stock(snapshot: &ScopedEntitySnapshot) -> Option<i32> {
    let tag: Tag = fastnbt::from_bytes(&snapshot.entity().nbt).ok()?;
    let Value::Compound(stock) = tag.get("Stock")? else {
        return None;
    };
    count(stock)
}

fn change(snapshot: &ScopedEntitySnapshot, amount: i32) -> Option<Vec<u8>> {
    let next = stock(snapshot)?.checked_add(amount)?;
    if !(1..=64).contains(&next) {
        return None;
    }
    let mut tag: Tag = fastnbt::from_bytes(&snapshot.entity().nbt).ok()?;
    tag.insert("Stock".into(), Value::Compound(stack(next)));
    fastnbt::to_bytes(&tag).ok()
}

fn edit<'a>(expected: &'a ScopedEntitySnapshot, replacement: &'a [u8]) -> DimensionParticipant<'a> {
    DimensionParticipant {
        expected,
        replacement,
    }
}

fn cells() -> Option<(ScopedEntitySnapshot, ScopedEntitySnapshot)> {
    let worlds = loaded_worlds::require().ok()?;
    Some((
        worlds.entity_snapshot(OVERWORLD, POS)?,
        worlds.entity_snapshot(NETHER, POS)?,
    ))
}

fn run(world: World<'_>, tag: u64) -> Option<bool> {
    let worlds = loaded_worlds::require().ok()?;
    let tx = multi_entity_cas::require_dimensions().ok()?;
    if tag == 3 {
        *CAPTURED.lock().ok()? = Some(worlds.entity_snapshot(NETHER, POS)?);
        return Some(true);
    }
    if tag == 4 || tag == 5 {
        let local = worlds.entity_snapshot(OVERWORLD, POS)?;
        let captured = CAPTURED.lock().ok()?.clone()?;
        let local_after = change(&local, -1)?;
        let remote_after = change(&captured, 1)?;
        let observed = worlds.entity_snapshot(NETHER, POS);
        if tag == 4 && observed.is_some() || tag == 5 && observed.is_none() {
            return Some(false);
        }
        return Some(
            !tx.compare(
                world,
                &[edit(&local, &local_after), edit(&captured, &remote_after)],
            ) && worlds.entity_snapshot(OVERWORLD, POS)?.entity().nbt == local.entity().nbt
                && worlds
                    .entity_snapshot(NETHER, POS)
                    .map(|s| s.entity().nbt.clone())
                    == observed.map(|s| s.entity().nbt.clone()),
        );
    }
    let (local, remote) = cells()?;
    let (a, b) = (stock(&local)?, stock(&remote)?);
    if tag == 6 {
        // Opaque resource capacity belongs to the consumer. Refuse a full
        // destination before constructing any transaction.
        return Some(
            b == 64
                && change(&remote, 1).is_none()
                && stock(&worlds.entity_snapshot(OVERWORLD, POS)?)? == a,
        );
    }
    let delta = if tag == 1 {
        -2
    } else if tag == 2 {
        2
    } else {
        return None;
    };
    let a_after = change(&local, delta)?;
    let b_after = change(&remote, -delta)?;
    // An unchanged duplicate guard and a forged replacement must not debit.
    let mut invalid: Tag = fastnbt::from_bytes(&b_after).ok()?;
    invalid.insert("x".into(), Value::Int(POS.x + 1));
    let invalid = fastnbt::to_bytes(&invalid).ok()?;
    if tx.compare(
        world,
        &[edit(&local, &a_after), edit(&local, &local.entity().nbt)],
    ) || tx.compare(world, &[edit(&local, &a_after), edit(&remote, &invalid)])
    {
        return Some(false);
    }
    // Pass the descriptors in reverse order on alternate directions.
    let edits = if tag == 1 {
        [edit(&remote, &b_after), edit(&local, &a_after)]
    } else {
        [edit(&local, &a_after), edit(&remote, &b_after)]
    };
    if !tx.compare(world, &edits) || tx.compare(world, &edits) {
        return Some(false);
    }
    let (actual_a, actual_b) = cells()?;
    Some(stock(&actual_a)? == a + delta && stock(&actual_b)? == b - delta)
}

fn player_run(world: World<'_>, player: Entity<'_>, tag: u64) -> Option<bool> {
    let (local, remote) = cells()?;
    let tx = multi_entity_cas::require_dimensions().ok()?;
    let delta = if tag == 7 { 2 } else { -2 };
    let before = player.player_inventory_stack(0)?;
    let amount = count(&fastnbt::from_bytes(&before).ok()?)?;
    let after_amount = amount.checked_sub(delta)?;
    if !(1..=64).contains(&after_amount) {
        return Some(false);
    }
    let after = fastnbt::to_bytes(&stack(after_amount)).ok()?;
    let remote_after = change(&remote, delta)?;
    let stale = fastnbt::to_bytes(&stack(amount + 1)).ok()?;
    let edits: Vec<_> = if tag == 7 {
        vec![edit(&remote, &remote_after), edit(&local, &local.entity().nbt)]
    } else {
        vec![edit(&remote, &remote_after)]
    };
    let slot = SlotEdit {
        slot: 0,
        expected: &before,
        replacement: &after,
    };
    let stale_accepted = tx.compare_player(
        world,
        player,
        &[SlotEdit {
            slot: 0,
            expected: &stale,
            replacement: &after,
        }],
        &edits,
    );
    let duplicate_accepted = tx.compare_player(
        world,
        player,
        &[
            slot,
            SlotEdit {
                slot: 0,
                expected: &before,
                replacement: &after,
            },
        ],
        &edits,
    );
    if stale_accepted || duplicate_accepted || player.player_inventory_stack(0)? != before {
        moddedmc_api::info(&format!(
            "dimension player invalid acceptance stale={stale_accepted} duplicate={duplicate_accepted}"
        ));
        return Some(false);
    }
    if !tx.compare_player(
        world,
        player,
        &[SlotEdit {
            slot: 0,
            expected: &before,
            replacement: &after,
        }],
        &edits,
    ) {
        moddedmc_api::info("dimension player valid transaction rejected");
        return Some(false);
    }
    if tx.compare_player(
        world,
        player,
        &[SlotEdit {
            slot: 0,
            expected: &before,
            replacement: &after,
        }],
        &edits,
    ) {
        moddedmc_api::info("dimension player stale replay accepted");
        return Some(false);
    }
    let (a, b) = cells()?;
    Some(
        a.entity().nbt == local.entity().nbt
            && stock(&b)? == stock(&remote)? + delta
            && count(&fastnbt::from_bytes(&player.player_inventory_stack(0)?).ok()?)?
                == after_amount,
    )
}

fn tick(world: World<'_>, _: u64, _: &[content::ContentEvent]) {
    if world.dimension_id() != Some(OVERWORLD) {
        return;
    }
    let tag = PENDING.swap(0, Ordering::SeqCst);
    if tag != 0 {
        let passed = run(world, tag) == Some(true);
        moddedmc_api::info(&format!("dimension CAS tag={tag} passed={passed}"));
    }
}

struct Fixture;
impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?.require_extension(WorldExtension::ContentEntityTransaction)?;
        loaded_worlds::require()?.require_extension(WorldExtension::ContentEntityTransaction)?;
        multi_entity_cas::require_dimensions()?;
        let entities = entities::require()?;
        entities.require_extension(EntitiesExtension::Player)?;
        entities.require_extension(EntitiesExtension::PlayerInventory)
    }
    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let api = content::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        api.on_tick(reg, tick)?;
        api.add_block(
            reg,
            &Block {
                id: BLOCK,
                display_name: "Dimension Ledger",
                entity: BLOCK,
                item_model: "minecraft:item/stone",
                states: &[State {
                    properties: "",
                    physical: "minecraft:stone",
                    model: "minecraft:block/stone",
                    rotating_model: "",
                    x: 0,
                    y: 0,
                    orientation: [0., 0., 0., 1.],
                    shape: &[],
                }],
            },
            None,
        )?;
        for (name, tag) in [
            ("dim_send", 1),
            ("dim_return", 2),
            ("dim_capture", 3),
            ("dim_unloaded", 4),
            ("dim_stale", 5),
            ("dim_full", 6),
            ("dim_deposit", 7),
            ("dim_withdraw", 8),
        ] {
            reg.add_command(name, "Dimension transaction probe", tag)?;
        }
        Ok(())
    }
    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        if tag >= 7 {
            let passed = command
                .player
                .as_ref()
                .and_then(|p| p.with_entity_context(|world, player| player_run(world, player, tag)))
                .flatten()
                .unwrap_or(false);
            moddedmc_api::info(&format!("dimension CAS tag={tag} passed={passed}"));
            return i32::from(passed);
        }
        if PENDING
            .compare_exchange(0, tag, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return 0;
        }
        command.reply("Dimension transaction queued on world tick");
        1
    }
}

moddedmc_api::export_mod!(Fixture, id = "dimension_cas_probe");
