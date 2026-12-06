//! Released ConfigurationCardItem: copy configuration (not inventory or tasks),
//! then apply only to the same block-entity type. Upgrades are paid by the
//! applying player; the card merely stores their exact stack templates.
use crate::{
    OPERATIONS, RUNTIME,
    autocrafting::Autocrafter,
    blocks,
    constructor::Constructor,
    destructor::Destructor,
    detector::Detector,
    disk_interface::Interface,
    network::Role,
    security_manager::Manager,
    settings::{Compound, Settings},
    stack::Stack,
    storage_policy::Policy,
    transfer::{External, Port},
    wireless::Transmitter,
};
use fastnbt::Value;
use moddedmc_api::{
    interaction::{UseItem, UseOnBlock, UseResult},
    player_transactions::{BlockEntityEdit, SlotEdit},
};

pub const ID: &str = "refinedstorage:configuration_card";
const KEY: &str = "refinedstorage:configuration_card";

#[derive(Debug)]
struct Card {
    kind: String,
    config: Compound,
}

fn capture(kind: &str, role: Role, root: &Compound) -> Option<Card> {
    let mut config = Compound::new();
    match role {
        Role::Importer | Role::Exporter => {
            Port::decode(root, role == Role::Exporter)?.encode(&mut config)?
        }
        Role::External => External::decode(root)?.encode(&mut config)?,
        Role::Drive | Role::Storage => Policy::decode(root)?.encode(&mut config)?,
        Role::DiskInterface => {
            let state = Interface::decode(root)?;
            Interface {
                policy: state.policy,
                extract: state.extract,
                fluid_filters: state.fluid_filters,
                ..Default::default()
            }
            .encode(&mut config)?;
        }
        Role::Detector => Detector::decode(root)?.encode(&mut config)?,
        Role::Relay => crate::relay::Config::decode(root)?.encode(&mut config)?,
        Role::StorageMonitor => {
            let mut state = crate::storage_monitor::Monitor::decode(root)?;
            state.fluid_edit = false;
            state.encode(&mut config)?
        }
        Role::Constructor => {
            let mut state = Constructor::decode(root)?;
            if state.scheduling != crate::constructor::Scheduling::RoundRobin {
                state.index = 0;
            }
            state.encode(&mut config)?;
        }
        Role::Destructor => {
            let mut state = Destructor::decode(root)?;
            state.fluid_edit = false;
            state.encode(&mut config)?;
        }
        Role::Wireless => Transmitter::decode(root)?.encode(&mut config)?,
        Role::NetworkTransmitter => {
            crate::bridge::Transmitter::copy_configuration(root, &mut config)?;
        }
        Role::SecurityManager => {
            let mut state = Manager::default();
            state.redstone = Manager::decode(root)?.redstone;
            state.encode(&mut config)?;
        }
        Role::Autocrafter => {
            let state = Autocrafter::decode(root)?;
            Autocrafter {
                lock_mode: state.lock_mode,
                upgrades: state.upgrades,
                ..Default::default()
            }
            .encode(&mut config)?;
        }
        _ => {}
    }
    if let Some(name) = root.get("CustomName") {
        config.insert("CustomName".into(), name.clone());
    }
    Some(Card {
        kind: kind.into(),
        config,
    })
}

/// Apply typed fields only; never restore opaque NBT from the card directly.
/// `pay` reserves one real matching inventory item iff installation succeeded.
fn apply(
    card: &Card,
    kind: &str,
    role: Role,
    root: &mut Compound,
    mut pay: impl FnMut(&Stack, &mut dyn FnMut(&Stack) -> bool),
) -> Option<()> {
    if card.kind != kind {
        return None;
    }
    let config = &card.config;
    match role {
        Role::Importer | Role::Exporter => {
            let exporter = role == Role::Exporter;
            let mut state = Port::decode(config, exporter)?;
            let desired = std::mem::take(&mut state.upgrades);
            state.upgrades = Port::decode(root, exporter)?.upgrades;
            for item in desired {
                pay(&item, &mut |stack| state.install_item(stack));
            }
            state.encode(root)?;
        }
        Role::External => External::decode(config)?.encode(root)?,
        Role::Drive | Role::Storage => Policy::decode(config)?.encode(root)?,
        Role::DiskInterface => {
            let mut state = Interface::decode(root)?;
            let copied = Interface::decode(config)?;
            let mut policy = copied.policy;
            let desired = std::mem::replace(&mut policy.upgrades, state.policy.upgrades);
            for item in desired {
                pay(&item, &mut |stack| policy.install_item(stack));
            }
            state.policy = policy;
            state.extract = copied.extract;
            state.fluid_filters = copied.fluid_filters;
            state.encode(root)?;
        }
        Role::Detector => Detector::decode(config)?.encode(root)?,
        Role::Relay => crate::relay::Config::decode(config)?.encode(root)?,
        Role::StorageMonitor => {
            let mut state = crate::storage_monitor::Monitor::decode(config)?;
            state.fluid_edit = crate::storage_monitor::Monitor::decode(root)?.fluid_edit;
            state.encode(root)?;
        }
        Role::Constructor => {
            let mut state = Constructor::decode(config)?;
            let desired = std::mem::take(&mut state.upgrades);
            let current = Constructor::decode(root)?;
            if state.scheduling != crate::constructor::Scheduling::RoundRobin {
                state.index = 0;
            }
            state.upgrades = current.upgrades;
            for item in desired {
                pay(&item, &mut |stack| state.install_item(stack));
            }
            state.encode(root)?;
        }
        Role::Destructor => {
            let mut state = Destructor::decode(config)?;
            let desired = std::mem::take(&mut state.upgrades);
            let current = Destructor::decode(root)?;
            state.fluid_edit = current.fluid_edit;
            state.upgrades = current.upgrades;
            for item in desired {
                pay(&item, &mut |stack| state.install_item(stack));
            }
            state.encode(root)?;
        }
        Role::Wireless => {
            let desired = Transmitter::decode(config)?.upgrades;
            let mut state = Transmitter::decode(root)?;
            for item in desired {
                pay(&item, &mut |stack| state.install(stack));
            }
            state.encode(root)?;
        }
        Role::NetworkTransmitter => {
            let mut state = crate::bridge::Transmitter::decode(root)?;
            state.redstone = crate::bridge::Transmitter::decode(config)?.redstone;
            state.encode(root)?;
        }
        Role::SecurityManager => {
            let mut state = Manager::decode(root)?;
            state.redstone = Manager::decode(config)?.redstone;
            state.encode(root)?;
        }
        Role::Autocrafter => {
            let copied = Autocrafter::decode(config)?;
            let mut state = Autocrafter::decode(root)?;
            // readConfiguration sets the mode, not the saved task/lock state.
            state.lock_mode = copied.lock_mode;
            for item in copied.upgrades {
                pay(&item, &mut |stack| state.install_upgrade(stack));
            }
            state.encode(root)?;
        }
        _ => {}
    }
    match config.get("CustomName") {
        Some(name @ (Value::String(_) | Value::Compound(_))) => {
            root.insert("CustomName".into(), name.clone());
        }
        Some(_) => return None,
        None => {
            root.remove("CustomName");
        }
    }
    Some(())
}

fn decode(item: &Stack) -> Option<Option<Card>> {
    if item.id != ID || item.count != 1 {
        return None;
    }
    let Some(Value::Compound(components)) = item.key.get("components") else {
        return Some(None);
    };
    let Some(Value::Compound(data)) = components.get("minecraft:custom_data") else {
        return Some(None);
    };
    let Some(value) = data.get(KEY) else {
        return Some(None);
    };
    let Value::Compound(card) = value else {
        return None;
    };
    let (Some(Value::Int(1)), Some(Value::String(kind)), Some(Value::Compound(config))) =
        (card.get("v"), card.get("kind"), card.get("config"))
    else {
        return None;
    };
    Some(Some(Card {
        kind: kind.clone(),
        config: config.clone(),
    }))
}

fn encode(item: &Stack, card: Card) -> Option<Vec<u8>> {
    let mut root = item.key.clone();
    root.insert("count".into(), Value::Int(1));
    let Value::Compound(components) = root
        .entry("components".into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    else {
        return None;
    };
    let Value::Compound(data) = components
        .entry("minecraft:custom_data".into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    else {
        return None;
    };
    data.insert(
        KEY.into(),
        Value::Compound(Compound::from([
            ("v".into(), Value::Int(1)),
            ("kind".into(), Value::String(card.kind)),
            ("config".into(), Value::Compound(card.config)),
        ])),
    );
    let bytes = fastnbt::to_bytes(&root).ok()?;
    (bytes.len() <= moddedmc_api::abi::MAX_STACK_BYTES).then_some(bytes)
}

pub fn use_on(ctx: &mut UseOnBlock<'_>) -> UseResult {
    if ctx.item != ID {
        return UseResult::Pass;
    }
    let Some(api) = RUNTIME.get().copied() else {
        return UseResult::Consume;
    };
    let Some(player) = ctx.player else {
        return UseResult::Consume;
    };
    let Ok(_guard) = OPERATIONS.lock() else {
        return UseResult::Consume;
    };
    let Some(snapshot) = ctx.world.entity_snapshot(ctx.position) else {
        return UseResult::Consume;
    };
    let Some((definition, _)) = blocks::kind(api.content, snapshot.state) else {
        return UseResult::Consume;
    };
    if !player.as_player().is_some_and(|player| {
        crate::security_manager::can_open(api, ctx.world, ctx.position, definition.role, &player)
    }) {
        ctx.action_bar("No permission to configure this network device");
        return UseResult::Consume;
    }
    let Ok(mut root) = fastnbt::from_bytes::<Compound>(&snapshot.nbt) else {
        return UseResult::Consume;
    };
    let Some(item) = ctx.stack.read().as_deref().and_then(Stack::parse) else {
        return UseResult::Consume;
    };
    let Some(card) = decode(&item) else {
        ctx.action_bar("Invalid configuration card");
        return UseResult::Consume;
    };
    let Some(card) = card else {
        let copied =
            capture(definition.id, definition.role, &root).and_then(|card| encode(&item, card));
        if copied.is_some_and(|bytes| ctx.stack.write(&bytes)) {
            ctx.action_bar(&format!("Copied configuration: {}", definition.label));
        } else {
            ctx.action_bar("Configuration could not be copied");
        }
        return UseResult::Consume;
    };
    if card.kind != definition.id {
        ctx.action_bar("Configuration card is configured for a different block type");
        return UseResult::Consume;
    }
    // Keep one exact preimage per slot. Multiple matching upgrade templates
    // can consume from the same stack, but never more than its original count.
    let mut inventory: Vec<_> = (0..36)
        .filter_map(|slot| {
            let bytes = player.player_inventory_stack(slot)?;
            let item = Stack::parse(&bytes)?;
            let remaining = item.count;
            Some((slot, bytes, item, remaining))
        })
        .collect();
    if apply(
        &card,
        definition.id,
        definition.role,
        &mut root,
        |desired, install| {
            if let Some((_, _, item, remaining)) = inventory
                .iter_mut()
                .find(|(_, _, item, remaining)| *remaining > 0 && item.same_item(desired))
                && install(item)
            {
                *remaining -= 1;
            }
        },
    )
    .is_none()
    {
        ctx.action_bar("Invalid configuration card");
        return UseResult::Consume;
    }
    let Some(edits) = inventory
        .iter()
        .filter(|(_, _, item, remaining)| *remaining != item.count)
        .map(|(slot, before, item, remaining)| {
            Some((
                *slot,
                before,
                if *remaining == 0 {
                    Vec::new()
                } else {
                    item.with_count(*remaining)?
                },
            ))
        })
        .collect::<Option<Vec<_>>>()
    else {
        return UseResult::Consume;
    };
    let Ok(replacement) = fastnbt::to_bytes(&root) else {
        return UseResult::Consume;
    };
    let success = if edits.is_empty() {
        ctx.world
            .compare_entity(ctx.position, &snapshot, &replacement)
    } else {
        let slots: Vec<_> = edits
            .iter()
            .map(|(slot, before, after)| SlotEdit {
                slot: *slot,
                expected: before,
                replacement: after,
            })
            .collect();
        api.player_transactions.compare(
            ctx.world,
            player,
            &slots,
            Some(BlockEntityEdit {
                position: ctx.position,
                expected: &snapshot,
                replacement: &replacement,
            }),
        )
    };
    if success {
        ctx.action_bar("Applied configuration");
        UseResult::Success
    } else {
        ctx.action_bar("Configuration target or inventory changed");
        UseResult::Consume
    }
}

pub fn use_item(ctx: &mut UseItem<'_>) -> UseResult {
    if ctx.item != ID || !ctx.sneaking() {
        return UseResult::Pass;
    }
    if Stack::of(ID).is_some_and(|item| ctx.stack.write(&item.raw)) {
        if let Some(player) = ctx.player.and_then(|entity| entity.as_player()) {
            player.action_bar("Cleared configuration");
        }
        UseResult::Consume
    } else {
        UseResult::Fail
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constructor_card_copies_released_round_robin_index_but_not_unpaid_upgrades() {
        let kind = "refinedstorage:constructor";
        let mut source = Constructor {
            index: 7,
            drop_items: true,
            scheduling: crate::constructor::Scheduling::RoundRobin,
            ..Default::default()
        };
        let speed = Stack::of("refinedstorage:speed_upgrade").unwrap();
        assert!(source.install_item(&speed));
        let mut root = Compound::new();
        source.encode(&mut root).unwrap();
        let card = capture(kind, Role::Constructor, &root).unwrap();
        assert_eq!(Constructor::decode(&card.config).unwrap().index, 7);
        let target = Constructor {
            index: 2,
            ..Default::default()
        };
        target.encode(&mut root).unwrap();
        apply(&card, kind, Role::Constructor, &mut root, |_, _| {}).unwrap();
        let state = Constructor::decode(&root).unwrap();
        assert_eq!(state.index, 7);
        assert!(state.drop_items);
        assert_eq!(state.scheduling, crate::constructor::Scheduling::RoundRobin);
        assert!(state.upgrades.is_empty());
        apply(
            &card,
            kind,
            Role::Constructor,
            &mut root,
            |wanted, install| {
                assert!(wanted.same_item(&speed));
                assert!(install(&speed));
            },
        )
        .unwrap();
        assert_eq!(Constructor::decode(&root).unwrap().upgrades.len(), 1);
    }

    #[test]
    fn storage_monitor_card_copies_fluid_not_the_edit_selector() {
        let kind = "refinedstorage:storage_monitor";
        let mut source = crate::storage_monitor::Monitor {
            fluid: Some(crate::fluid_storage::Resource::vanilla("minecraft:water")),
            fluid_edit: true,
            fuzzy: true,
            ..Default::default()
        };
        let mut root = Compound::new();
        source.encode(&mut root).unwrap();
        let card = capture(kind, Role::StorageMonitor, &root).unwrap();
        assert!(
            !crate::storage_monitor::Monitor::decode(&card.config)
                .unwrap()
                .fluid_edit
        );
        source.fluid = None;
        source.fluid_edit = false;
        source.fuzzy = false;
        source.filter = Stack::of("minecraft:iron_ingot");
        source.encode(&mut root).unwrap();
        apply(&card, kind, Role::StorageMonitor, &mut root, |_, _| {}).unwrap();
        let saved = crate::storage_monitor::Monitor::decode(&root).unwrap();
        assert!(saved.filter.is_none());
        assert!(saved.fuzzy);
        assert!(!saved.fluid_edit);
        assert_eq!(
            saved.fluid,
            Some(crate::fluid_storage::Resource::vanilla("minecraft:water"))
        );
    }

    #[test]
    fn disk_interface_card_copies_mode_without_copying_cartridges() {
        let kind = "refinedstorage:disk_interface";
        let mut source = Interface::default();
        source.disks[0] = Stack::of("refinedstorage:1k_storage_disk");
        source.extract = true;
        source.fluid_filters[7] = Some(crate::fluid_storage::Resource::vanilla("minecraft:water"));
        source.fluid_edit = true;
        let speed = Stack::of("refinedstorage:speed_upgrade").unwrap();
        assert!(source.policy.install_item(&speed));
        let mut root = Compound::new();
        source.encode(&mut root).unwrap();
        let card = capture(kind, Role::DiskInterface, &root).unwrap();
        assert!(
            Interface::decode(&card.config)
                .unwrap()
                .disks
                .iter()
                .all(Option::is_none)
        );

        let mut target = Interface::default();
        target.disks[4] = Stack::of("refinedstorage:4k_storage_disk");
        target.encode(&mut root).unwrap();
        apply(&card, kind, Role::DiskInterface, &mut root, |_, _| {}).unwrap();
        let state = Interface::decode(&root).unwrap();
        assert!(state.extract);
        assert!(!state.fluid_edit);
        assert_eq!(state.fluid_filters[7], source.fluid_filters[7]);
        assert!(state.disks[0].is_none());
        assert_eq!(
            state.disks[4].as_ref().unwrap().id,
            "refinedstorage:4k_storage_disk"
        );
        assert!(state.policy.upgrades.is_empty());
        apply(
            &card,
            kind,
            Role::DiskInterface,
            &mut root,
            |wanted, install| {
                assert!(wanted.same_item(&speed));
                assert!(install(&speed));
            },
        )
        .unwrap();
        assert_eq!(Interface::decode(&root).unwrap().policy.upgrades.len(), 1);
    }

    #[test]
    fn storage_card_copies_policy_not_contents() {
        let kind = "refinedstorage:1k_storage_block";
        let mut source = Compound::new();
        let mut policy = Policy::default();
        assert!(policy.set_filter(7, Some(&Stack::of("minecraft:diamond").unwrap())));
        policy.encode(&mut source).unwrap();
        source.insert("refinedstorage_storage_block".into(), Value::Int(7));
        let card = capture(kind, Role::Storage, &source).unwrap();
        assert!(!card.config.contains_key("refinedstorage_storage_block"));
        let mut target = Compound::from([("refinedstorage_storage_block".into(), Value::Int(8))]);
        apply(&card, kind, Role::Storage, &mut target, |_, _| {}).unwrap();
        assert_eq!(
            target.get("refinedstorage_storage_block"),
            Some(&Value::Int(8))
        );
        assert!(
            Policy::decode(&target)
                .unwrap()
                .filters
                .iter()
                .nth(7)
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn copies_filters_but_never_creates_unpaid_upgrades_or_copies_storage() {
        let mut source = Port::defaults(false);
        let speed = Stack::of("refinedstorage:speed_upgrade").unwrap();
        let diamond = Stack::of("minecraft:diamond").unwrap();
        assert!(source.install_item(&speed));
        assert!(source.filters.set(7, Some(&diamond)));
        source.allowlist = true;
        let mut root = Compound::new();
        source.encode(&mut root).unwrap();
        root.insert("foreign".into(), Value::Int(7));
        let card = capture("refinedstorage:importer", Role::Importer, &root).unwrap();
        let bytes = encode(&Stack::of(ID).unwrap(), card).unwrap();
        let card = decode(&Stack::parse(&bytes).unwrap()).unwrap().unwrap();
        let mut target = Compound::from([("foreign".into(), Value::Int(8))]);
        assert!(
            apply(
                &card,
                "refinedstorage:exporter",
                Role::Exporter,
                &mut target,
                |_, _| {}
            )
            .is_none()
        );
        apply(
            &card,
            "refinedstorage:importer",
            Role::Importer,
            &mut target,
            |_, _| {},
        )
        .unwrap();
        let state = Port::decode(&target, false).unwrap();
        assert!(state.upgrades.is_empty());
        assert!(state.allows(&diamond));
        assert!(
            state
                .filters
                .iter()
                .nth(7)
                .unwrap()
                .as_ref()
                .unwrap()
                .same_item(&diamond)
        );
        assert_eq!(target.get("foreign"), Some(&Value::Int(8)));
        apply(
            &card,
            "refinedstorage:importer",
            Role::Importer,
            &mut target,
            |desired, install| {
                assert!(desired.same_item(&speed));
                assert!(install(&speed));
            },
        )
        .unwrap();
        assert_eq!(Port::decode(&target, false).unwrap().upgrades.len(), 1);
    }
}
