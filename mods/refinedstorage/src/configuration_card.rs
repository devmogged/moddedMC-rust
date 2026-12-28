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

/// The Fabric block entities for these families each use one BlockEntityType
/// for all their registered colors. Translate only known variants in those
/// families, not arbitrary suffixes or all native devices sharing a role.
fn configuration_type(kind: &str) -> &str {
    crate::colors::variants()
        .find(|variant| {
            variant.id == kind
                && matches!(
                    variant.base,
                    "refinedstorage:importer"
                        | "refinedstorage:exporter"
                        | "refinedstorage:external_storage"
                        | "refinedstorage:detector"
                        | "refinedstorage:constructor"
                        | "refinedstorage:destructor"
                        | "refinedstorage:wireless_transmitter"
                        | "refinedstorage:autocrafter"
                        | "refinedstorage:autocrafting_monitor"
                        | "refinedstorage:cable"
                        | "refinedstorage:controller"
                        | "refinedstorage:creative_controller"
                        | "refinedstorage:grid"
                        | "refinedstorage:crafting_grid"
                        | "refinedstorage:pattern_grid"
                        | "refinedstorage:disk_interface"
                        | "refinedstorage:network_receiver"
                        | "refinedstorage:network_transmitter"
                        | "refinedstorage:security_manager"
                )
        })
        .map_or_else(
            || crate::release_catalog::configuration_family(kind).unwrap_or(kind),
            |variant| variant.base,
        )
}

fn matches_target(card: &Card, kind: &str) -> bool {
    configuration_type(&card.kind) == configuration_type(kind)
}

fn capture(kind: &str, role: Role, root: &Compound) -> Option<Card> {
    let mut config = Compound::new();
    match role {
        Role::Importer | Role::Exporter => {
            let mut state = Port::decode(root, role == Role::Exporter)?;
            state.fluid_edit = false;
            state.encode(&mut config)?;
        }
        Role::External => {
            let mut state = External::decode(root)?;
            state.fluid_edit = false;
            state.encode(&mut config)?;
        }
        Role::Drive | Role::Storage => {
            let mut state = Policy::decode(root)?;
            state.fluid_edit = false;
            state.encode(&mut config)?;
        }
        Role::Interface => {
            let mut state = crate::interface::Interface::decode(root)?;
            state.stock = Default::default();
            state.fluid_edit = false;
            state.encode(&mut config)?;
        }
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
        Role::Detector => {
            let mut state = Detector::decode(root)?;
            // The native fluid-entry toggle belongs to the local editor, not the card.
            state.fluid_edit = false;
            state.encode(&mut config)?;
        }
        Role::Relay => crate::relay::Config::decode(root)?.encode(&mut config)?,
        Role::StorageMonitor => {
            let mut state = crate::storage_monitor::Monitor::decode(root)?;
            state.fluid_edit = false;
            state.encode(&mut config)?
        }
        Role::Constructor => {
            let mut state = Constructor::decode(root)?;
            state.fluid_edit = false;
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
        Role::AutocrafterManager => crate::manager::Settings::decode(root)?.encode(&mut config)?,
        Role::Autocrafter => {
            let state = Autocrafter::decode(root)?;
            Autocrafter {
                lock_mode: state.lock_mode,
                priority: state.priority,
                hidden_from_manager: state.hidden_from_manager,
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
        kind: configuration_type(kind).into(),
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
    if !matches_target(card, kind) {
        return None;
    }
    let config = &card.config;
    match role {
        Role::Importer | Role::Exporter => {
            let exporter = role == Role::Exporter;
            let mut state = Port::decode(config, exporter)?;
            let desired = std::mem::take(&mut state.upgrades);
            let current = Port::decode(root, exporter)?;
            state.fluid_edit = current.fluid_edit;
            state.upgrades = current.upgrades;
            for item in desired {
                pay(&item, &mut |stack| state.install_item(stack));
            }
            state.encode(root)?;
        }
        Role::External => {
            let mut state = External::decode(config)?;
            state.fluid_edit = External::decode(root)?.fluid_edit;
            state.encode(root)?;
        }
        Role::Drive | Role::Storage => {
            let mut state = Policy::decode(config)?;
            state.fluid_edit = Policy::decode(root)?.fluid_edit;
            state.encode(root)?;
        }
        Role::Interface => {
            let mut state = crate::interface::Interface::decode(root)?;
            let copied = crate::interface::Interface::decode(config)?;
            state.redstone = copied.redstone;
            state.fuzzy = copied.fuzzy;
            state.requested = copied.requested;
            if let Some(upgrade) = copied.upgrade {
                pay(&upgrade, &mut |item| state.install(item));
            }
            state.encode(root)?;
        }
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
        Role::Detector => {
            let mut state = Detector::decode(config)?;
            state.fluid_edit = Detector::decode(root)?.fluid_edit;
            state.encode(root)?;
        }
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
            state.fluid_edit = current.fluid_edit;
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
            let copied = Transmitter::decode(config)?;
            let mut state = Transmitter::decode(root)?;
            state.redstone = copied.redstone;
            for item in copied.upgrades {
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
        Role::AutocrafterManager => crate::manager::Settings::decode(config)?.encode(root)?,
        Role::Autocrafter => {
            let copied = Autocrafter::decode(config)?;
            let mut state = Autocrafter::decode(root)?;
            // readConfiguration sets the mode, not the saved task/lock state.
            state.lock_mode = copied.lock_mode;
            if let Some(priority) = Autocrafter::explicit_configuration_priority(config) {
                state.priority = priority;
            }
            state.hidden_from_manager = copied.hidden_from_manager;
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

fn portable_label(kind: &str) -> Option<&'static str> {
    match kind {
        "refinedstorage:portable_grid" => Some("Portable Grid"),
        "refinedstorage:creative_portable_grid" => Some("Creative Portable Grid"),
        _ => None,
    }
}

fn capture_portable(kind: &str, root: &Compound) -> Option<Card> {
    portable_label(kind)?;
    let redstone = crate::portable_grid::configuration_redstone(root)?;
    Some(Card {
        kind: kind.into(),
        config: Compound::from([("rm".into(), Value::Int(redstone.id().into()))]),
    })
}

fn apply_portable(card: &Card, kind: &str, root: &mut Compound) -> Option<()> {
    portable_label(kind)?;
    (card.kind == kind).then_some(())?;
    crate::portable_grid::apply_configuration_redstone(root, &card.config)
}

/// The placed Portable Grid is an independent storage device, not a network
/// node. Its ordinary sneaking-with-item callback reaches the card after the
/// host's use permission checks. Keep this separate from the network path.
fn use_portable(
    ctx: &mut UseOnBlock<'_>,
    snapshot: &moddedmc_api::content::EntitySnapshot,
    kind: &str,
) -> UseResult {
    let Some(label) = portable_label(kind) else {
        return UseResult::Consume;
    };
    let Some(player) = ctx.player.and_then(|entity| entity.as_player()) else {
        return UseResult::Consume;
    };
    if !ctx.sneaking
        || crate::security_manager::player_uuid(&player).is_none()
        || !ctx
            .world
            .dimension_id()
            .is_some_and(|dimension| crate::within_reach(&player, dimension, ctx.position))
    {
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
        let copied = capture_portable(kind, &root).and_then(|card| encode(&item, card));
        if copied.is_some_and(|bytes| ctx.stack.write(&bytes)) {
            ctx.action_bar(&format!("Copied configuration: {label}"));
        } else {
            ctx.action_bar("Configuration could not be copied");
        }
        return UseResult::Consume;
    };
    if card.kind != kind {
        ctx.action_bar("Configuration card is configured for a different block type");
        return UseResult::Consume;
    }
    if apply_portable(&card, kind, &mut root).is_none() {
        ctx.action_bar("Invalid configuration card");
        return UseResult::Consume;
    }
    let Ok(replacement) = fastnbt::to_bytes(&root) else {
        return UseResult::Consume;
    };
    if ctx
        .world
        .compare_entity(ctx.position, snapshot, &replacement)
    {
        ctx.action_bar("Applied configuration");
        UseResult::Success
    } else {
        ctx.action_bar("Configuration target changed");
        UseResult::Consume
    }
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
        return crate::release_catalog::portable_id(api.content, snapshot.state)
            .map_or(UseResult::Consume, |kind| {
                use_portable(ctx, &snapshot, kind)
            });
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
    if !matches_target(&card, definition.id) {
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

#[test]
fn applying_an_interface_card_never_copies_stock_or_creates_an_upgrade() {
    use crate::interface::{Entry, ID, Interface};
    let mut source = Interface::default();
    source.requested[1] = Some(Entry::Item(Stack::of("minecraft:gold_ingot").unwrap()));
    source.stock[1] = source.requested[1].clone();
    source.upgrade = Stack::of(crate::constructor::AUTOCRAFTING_UPGRADE);
    let mut root = Compound::new();
    source.encode(&mut root).unwrap();
    let card = capture(ID, Role::Interface, &root).unwrap();
    assert!(
        Interface::decode(&card.config)
            .unwrap()
            .stock
            .iter()
            .all(Option::is_none)
    );

    let mut target = Interface::default();
    target.stock[1] = Some(Entry::Item(Stack::of("minecraft:diamond").unwrap()));
    target.encode(&mut root).unwrap();
    apply(&card, ID, Role::Interface, &mut root, |_, _| {}).unwrap();
    let saved = Interface::decode(&root).unwrap();
    assert!(matches!(&saved.requested[1],Some(Entry::Item(s)) if s.id=="minecraft:gold_ingot"));
    assert!(matches!(&saved.stock[1],Some(Entry::Item(s)) if s.id=="minecraft:diamond"));
    assert!(saved.upgrade.is_none());
    apply(&card, ID, Role::Interface, &mut root, |upgrade, pay| {
        assert!(pay(upgrade))
    })
    .unwrap();
    assert!(Interface::decode(&root).unwrap().upgrade.is_some());
}

#[test]
fn old_color_cards_match_only_registered_variants_of_the_same_type() {
    for (base, role) in [
        ("importer", Role::Importer),
        ("exporter", Role::Exporter),
        ("external_storage", Role::External),
        ("detector", Role::Detector),
        ("constructor", Role::Constructor),
        ("destructor", Role::Destructor),
        ("wireless_transmitter", Role::Wireless),
        ("autocrafter", Role::Autocrafter),
        ("autocrafting_monitor", Role::Monitor),
        ("cable", Role::Cable),
        ("controller", Role::Controller),
        ("creative_controller", Role::Controller),
        ("grid", Role::Grid),
        ("crafting_grid", Role::CraftingGrid),
        ("pattern_grid", Role::PatternGrid),
        ("disk_interface", Role::DiskInterface),
        ("network_receiver", Role::NetworkReceiver),
        ("network_transmitter", Role::NetworkTransmitter),
        ("security_manager", Role::SecurityManager),
    ] {
        let blue = format!("refinedstorage:blue_{base}");
        let red = format!("refinedstorage:red_{base}");
        let canonical = format!("refinedstorage:{base}");
        for id in [&blue, &red, &canonical] {
            assert!(
                blocks::definitions()
                    .any(|definition| definition.id == id.as_str() && definition.role == role)
            );
        }
        let card = capture(&blue, role, &Compound::new()).unwrap();
        assert_eq!(card.kind, canonical);
        let legacy = Card {
            kind: blue,
            config: card.config,
        };
        assert!(matches_target(&legacy, &red));
        assert!(matches_target(&legacy, &canonical));
        assert!(!matches_target(
            &legacy,
            "refinedstorage:blue_storage_block"
        ));
        assert!(!matches_target(
            &legacy,
            &format!("refinedstorage:fake_{base}")
        ));
    }
    assert_ne!(
        configuration_type("refinedstorage:red_exporter"),
        configuration_type("refinedstorage:red_importer"),
    );
    for (left, right) in [
        ("controller", "creative_controller"),
        ("grid", "crafting_grid"),
        ("grid", "pattern_grid"),
        ("crafting_grid", "pattern_grid"),
        ("network_receiver", "network_transmitter"),
        ("autocrafter", "autocrafting_monitor"),
    ] {
        let card = Card {
            kind: format!("refinedstorage:blue_{left}"),
            config: Compound::new(),
        };
        assert!(!matches_target(
            &card,
            &format!("refinedstorage:red_{right}")
        ));
    }
}

#[test]
fn applying_a_colored_autocrafter_card_keeps_runtime_state_and_requires_upgrade_payment() {
    use crate::{autocrafting::LockMode, storage_policy::Redstone};

    let source = Autocrafter {
        priority: -7,
        lock_mode: LockMode::UntilAllOutputsAreReceived,
        upgrades: vec![Stack::of("refinedstorage:speed_upgrade").unwrap()],
        ..Default::default()
    };
    let mut root = Compound::new();
    source.encode(&mut root).unwrap();
    let card = capture("refinedstorage:blue_autocrafter", Role::Autocrafter, &root).unwrap();
    assert_eq!(card.kind, "refinedstorage:autocrafter");

    let target = Autocrafter {
        priority: 14,
        redstone: Redstone::High,
        locked: true,
        was_powered: true,
        hidden_from_manager: true,
        upgrades: vec![Stack::of("refinedstorage:speed_upgrade").unwrap()],
        ..Default::default()
    };
    target.encode(&mut root).unwrap();
    let before = root.clone();
    assert!(
        apply(
            &card,
            "refinedstorage:red_autocrafting_monitor",
            Role::Monitor,
            &mut root,
            |_, _| panic!("different type must not offer an upgrade"),
        )
        .is_none()
    );
    assert_eq!(root, before);

    let mut offered = 0;
    apply(
        &card,
        "refinedstorage:red_autocrafter",
        Role::Autocrafter,
        &mut root,
        |desired, _| {
            offered += 1;
            assert!(desired.same_item(&source.upgrades[0]));
        },
    )
    .unwrap();
    let saved = Autocrafter::decode(&root).unwrap();
    assert_eq!(offered, 1);
    assert_eq!(saved.priority, source.priority);
    assert_eq!(saved.lock_mode, source.lock_mode);
    assert_eq!(saved.redstone, target.redstone);
    assert_eq!(saved.locked, target.locked);
    assert_eq!(saved.was_powered, target.was_powered);
    assert_eq!(saved.hidden_from_manager, source.hidden_from_manager);
    assert_eq!(saved.upgrades.len(), 1);
    assert!(saved.upgrades[0].same_item(&target.upgrades[0]));

    apply(
        &card,
        "refinedstorage:red_autocrafter",
        Role::Autocrafter,
        &mut root,
        |desired, install| assert!(install(desired)),
    )
    .unwrap();
    let saved = Autocrafter::decode(&root).unwrap();
    assert_eq!(saved.upgrades.len(), 2);
    assert!(saved.upgrades[0].same_item(&target.upgrades[0]));
    assert!(saved.upgrades[1].same_item(&source.upgrades[0]));
    assert_eq!(saved.priority, source.priority);
    assert_eq!(saved.lock_mode, source.lock_mode);
    assert_eq!(saved.hidden_from_manager, source.hidden_from_manager);
    assert_eq!(saved.locked, target.locked);
    assert_eq!(saved.was_powered, target.was_powered);
}

#[test]
fn registered_relay_and_manager_cards_keep_distinct_exact_types() {
    for (family, role) in [
        ("relay", Role::Relay),
        ("autocrafter_manager", Role::AutocrafterManager),
    ] {
        let blue = format!("refinedstorage:blue_{family}");
        let red = format!("refinedstorage:red_{family}");
        let base = format!("refinedstorage:{family}");
        let mut card = capture(&blue, role, &Compound::new()).unwrap();
        assert_eq!(card.kind, base);
        card.kind = blue;
        assert!(matches_target(&card, &red));
        assert!(matches_target(&card, &base));
        assert!(!matches_target(
            &card,
            &format!("refinedstorage:fake_{family}")
        ));
        assert!(!matches_target(&card, "refinedstorage:portable_grid"));
    }
    assert_ne!(
        configuration_type("refinedstorage:blue_relay"),
        configuration_type("refinedstorage:blue_autocrafter_manager"),
    );
}

#[test]
fn colored_manager_card_copies_redstone_without_replacing_unrelated_state() {
    use crate::storage_policy::Redstone;

    let mut root = Compound::new();
    crate::manager::Settings {
        redstone: Redstone::High,
    }
    .encode(&mut root)
    .unwrap();
    let mut card = capture(
        "refinedstorage:blue_autocrafter_manager",
        Role::AutocrafterManager,
        &root,
    )
    .unwrap();
    crate::manager::Settings {
        redstone: Redstone::Low,
    }
    .encode(&mut root)
    .unwrap();
    let sentinel = Value::String("retain target".into());
    root.insert("synthetic_witness".into(), sentinel.clone());
    let before = root.clone();
    assert!(
        apply(
            &card,
            "refinedstorage:red_relay",
            Role::Relay,
            &mut root,
            |_, _| panic!("different type must not offer an upgrade"),
        )
        .is_none()
    );
    assert_eq!(root, before);
    apply(
        &card,
        "refinedstorage:red_autocrafter_manager",
        Role::AutocrafterManager,
        &mut root,
        |_, _| panic!("manager has no upgrade template"),
    )
    .unwrap();
    assert_eq!(
        crate::manager::Settings::decode(&root).unwrap().redstone,
        Redstone::High
    );
    assert_eq!(root.get("synthetic_witness"), Some(&sentinel));

    // The source base class reads a missing redstone mode as Ignore.
    assert!(card.config.remove("rm").is_some());
    apply(
        &card,
        "refinedstorage:red_autocrafter_manager",
        Role::AutocrafterManager,
        &mut root,
        |_, _| panic!("manager has no upgrade template"),
    )
    .unwrap();
    assert_eq!(
        crate::manager::Settings::decode(&root).unwrap().redstone,
        Redstone::Ignore
    );
    assert_eq!(root.get("synthetic_witness"), Some(&sentinel));
}

#[test]
fn autocrafter_card_copies_manager_visibility_and_legacy_missing_means_visible() {
    let source = Autocrafter {
        hidden_from_manager: true,
        ..Default::default()
    };
    let mut root = Compound::new();
    source.encode(&mut root).unwrap();
    let mut card = capture("refinedstorage:blue_autocrafter", Role::Autocrafter, &root).unwrap();
    assert!(
        Autocrafter::decode(&card.config)
            .unwrap()
            .hidden_from_manager
    );

    let target = Autocrafter {
        locked: true,
        was_powered: true,
        upgrades: vec![Stack::of("refinedstorage:speed_upgrade").unwrap()],
        ..Default::default()
    };
    target.encode(&mut root).unwrap();
    apply(
        &card,
        "refinedstorage:red_autocrafter",
        Role::Autocrafter,
        &mut root,
        |_, _| panic!("no upgrade template offered"),
    )
    .unwrap();
    let saved = Autocrafter::decode(&root).unwrap();
    assert!(saved.hidden_from_manager);
    assert_eq!(saved.locked, target.locked);
    assert_eq!(saved.was_powered, target.was_powered);
    assert_eq!(saved.upgrades.len(), 1);
    assert!(saved.upgrades[0].same_item(&target.upgrades[0]));

    // A legacy card without the optional visibility field uses the released
    // default (visible), not its target's existing hidden mode.
    let Value::Compound(config) = card.config.get_mut("refinedstorage_autocrafting").unwrap()
    else {
        panic!("missing autocrafter configuration");
    };
    assert!(config.remove("vaum").is_some());
    apply(
        &card,
        "refinedstorage:red_autocrafter",
        Role::Autocrafter,
        &mut root,
        |_, _| panic!("no upgrade template offered"),
    )
    .unwrap();
    let saved = Autocrafter::decode(&root).unwrap();
    assert!(!saved.hidden_from_manager);
    assert_eq!(saved.locked, target.locked);
    assert_eq!(saved.was_powered, target.was_powered);
    assert_eq!(saved.upgrades.len(), 1);
    assert!(saved.upgrades[0].same_item(&target.upgrades[0]));
}

#[test]
fn legacy_autocrafter_card_priority_absence_preserves_target_but_zero_applies() {
    use crate::{autocrafting::LockMode, storage_policy::Redstone};

    let source = Autocrafter {
        lock_mode: LockMode::UntilAllOutputsAreReceived,
        hidden_from_manager: true,
        ..Default::default()
    };
    let mut source_root = Compound::new();
    source.encode(&mut source_root).unwrap();
    let target = Autocrafter {
        priority: 19,
        redstone: Redstone::High,
        locked: true,
        was_powered: true,
        upgrades: vec![Stack::of("refinedstorage:speed_upgrade").unwrap()],
        ..Default::default()
    };
    let blank = Stack::of(ID).unwrap();
    for (field, expected) in [
        (None, Some(19)),
        (Some(Value::Int(0)), Some(0)),
        (Some(Value::Int(-7)), Some(-7)),
        (Some(Value::String("invalid".into())), None),
    ] {
        let mut card = capture(
            "refinedstorage:blue_autocrafter",
            Role::Autocrafter,
            &source_root,
        )
        .unwrap();
        let Value::Compound(config) = card.config.get_mut("refinedstorage_autocrafting").unwrap()
        else {
            panic!("missing autocrafter configuration");
        };
        if let Some(field) = field {
            assert!(config.insert("pri".into(), field).is_some());
        } else {
            assert!(config.remove("pri").is_some());
        }
        // Exercise the actual existing version-one card encode/decode path.
        let raw = encode(&blank, card).unwrap();
        let card = decode(&Stack::parse(&raw).unwrap()).unwrap().unwrap();

        let mut root = Compound::new();
        target.encode(&mut root).unwrap();
        let before = root.clone();
        let result = apply(
            &card,
            "refinedstorage:red_autocrafter",
            Role::Autocrafter,
            &mut root,
            |_, _| panic!("no upgrade template offered"),
        );
        if let Some(expected) = expected {
            result.unwrap();
            let saved = Autocrafter::decode(&root).unwrap();
            assert_eq!(saved.priority, expected);
            assert_eq!(saved.lock_mode, source.lock_mode);
            assert_eq!(saved.hidden_from_manager, source.hidden_from_manager);
            assert_eq!(saved.redstone, target.redstone);
            assert_eq!(saved.locked, target.locked);
            assert_eq!(saved.was_powered, target.was_powered);
            assert_eq!(saved.upgrades.len(), 1);
            assert!(saved.upgrades[0].same_item(&target.upgrades[0]));
        } else {
            assert!(result.is_none());
            assert_eq!(root, before);
        }
    }
}

#[test]
fn applying_a_wireless_card_copies_mode_without_creating_unpaid_upgrades() {
    use crate::{storage_policy::Redstone, wireless::RANGE};

    let source = Transmitter {
        upgrades: vec![Stack::of(RANGE).unwrap()],
        redstone: Redstone::High,
    };
    let mut root = Compound::new();
    source.encode(&mut root).unwrap();
    let mut card = capture("refinedstorage:wireless_transmitter", Role::Wireless, &root).unwrap();

    let target = Transmitter {
        upgrades: vec![Stack::of(RANGE).unwrap()],
        redstone: Redstone::Low,
    };
    target.encode(&mut root).unwrap();
    let mut offered = 0;
    apply(
        &card,
        "refinedstorage:wireless_transmitter",
        Role::Wireless,
        &mut root,
        |desired, _| {
            offered += 1;
            assert!(desired.same_item(&source.upgrades[0]));
        },
    )
    .unwrap();
    let saved = Transmitter::decode(&root).unwrap();
    assert_eq!(offered, 1);
    assert_eq!(saved.redstone, Redstone::High);
    assert_eq!(saved.upgrades.len(), 1);
    assert!(saved.upgrades[0].same_item(&target.upgrades[0]));

    apply(
        &card,
        "refinedstorage:red_wireless_transmitter",
        Role::Wireless,
        &mut root,
        |desired, pay| assert!(pay(desired)),
    )
    .unwrap();
    let saved = Transmitter::decode(&root).unwrap();
    assert_eq!(saved.redstone, Redstone::High);
    assert_eq!(saved.upgrades.len(), 2);
    assert!(saved.upgrades[0].same_item(&target.upgrades[0]));
    assert!(saved.upgrades[1].same_item(&source.upgrades[0]));

    // Released cards written before mode was present decode to Ignore, not
    // the current target's mode and not an implicit paid upgrade.
    let Value::Compound(saved_card) = card.config.get_mut("refinedstorage_wireless").unwrap()
    else {
        panic!("missing wireless configuration");
    };
    assert!(saved_card.remove("redstone").is_some());
    apply(
        &card,
        "refinedstorage:red_wireless_transmitter",
        Role::Wireless,
        &mut root,
        |_, _| {},
    )
    .unwrap();
    let saved = Transmitter::decode(&root).unwrap();
    assert_eq!(saved.redstone, Redstone::Ignore);
    assert_eq!(saved.upgrades.len(), 2);
}

#[test]
fn detector_card_copies_typed_settings_without_replacing_the_local_editor_mode() {
    use crate::{detector::Mode, fluid_storage::Resource};

    let blank = Stack::of(ID).unwrap();
    for source_edit in [false, true] {
        let source = Detector {
            filter: source_edit.then(|| Stack::of("minecraft:gold_ingot").unwrap()),
            fluid: (!source_edit).then(|| Resource {
                id: "minecraft:water".into(),
                components: Compound::new(),
            }),
            fluid_edit: source_edit,
            amount: 17,
            fraction: 125,
            mode: Mode::Above,
            fuzzy: true,
        };
        let mut root = Compound::new();
        source.encode(&mut root).unwrap();
        let before = root.clone();
        let mut card = capture("refinedstorage:blue_detector", Role::Detector, &root).unwrap();
        assert_eq!(root, before);
        assert!(!Detector::decode(&card.config).unwrap().fluid_edit);

        // An existing version-one card may still carry the old editor flag.
        let Value::Compound(config) = card.config.get_mut("refinedstorage_detector").unwrap()
        else {
            panic!("missing detector configuration");
        };
        config.insert("fluid_edit".into(), Value::Byte(i8::from(source_edit)));
        let raw = encode(&blank, card).unwrap();
        let card = decode(&Stack::parse(&raw).unwrap()).unwrap().unwrap();

        let target = Detector {
            fluid_edit: !source_edit,
            amount: 99,
            mode: Mode::Under,
            ..Default::default()
        };
        target.encode(&mut root).unwrap();
        let sentinel = Value::String("retain target".into());
        root.insert("synthetic_witness".into(), sentinel.clone());
        apply(
            &card,
            "refinedstorage:red_detector",
            Role::Detector,
            &mut root,
            |_, _| panic!("detector has no upgrade template"),
        )
        .unwrap();

        let mut expected = source.clone();
        expected.fluid_edit = target.fluid_edit;
        let mut expected_root = Compound::new();
        expected.encode(&mut expected_root).unwrap();
        assert_eq!(
            root.get("refinedstorage_detector"),
            expected_root.get("refinedstorage_detector")
        );
        assert_eq!(root.get("synthetic_witness"), Some(&sentinel));
    }
}

#[test]
fn detector_card_refuses_malformed_source_or_target_editor_data() {
    let source = Detector {
        fluid_edit: true,
        ..Default::default()
    };
    let mut root = Compound::new();
    source.encode(&mut root).unwrap();
    let mut card = capture("refinedstorage:detector", Role::Detector, &root).unwrap();
    let Value::Compound(config) = card.config.get_mut("refinedstorage_detector").unwrap() else {
        panic!("missing detector configuration");
    };
    config.insert("fluid_edit".into(), Value::Byte(2));
    let before = root.clone();
    assert!(
        apply(
            &card,
            "refinedstorage:detector",
            Role::Detector,
            &mut root,
            |_, _| panic!("invalid card must not offer upgrades"),
        )
        .is_none()
    );
    assert_eq!(root, before);

    let card = capture("refinedstorage:detector", Role::Detector, &root).unwrap();
    let Value::Compound(config) = root.get_mut("refinedstorage_detector").unwrap() else {
        panic!("missing detector data");
    };
    config.insert("fluid_edit".into(), Value::Byte(2));
    let before = root.clone();
    assert!(
        apply(
            &card,
            "refinedstorage:detector",
            Role::Detector,
            &mut root,
            |_, _| panic!("invalid target must not offer upgrades"),
        )
        .is_none()
    );
    assert_eq!(root, before);
}

#[test]
fn importer_and_exporter_cards_keep_editor_mode_local_and_paid_upgrades() {
    use crate::{
        constructor::Scheduling, fluid_storage::Resource, storage_policy::Redstone,
        transfer::Upgrade,
    };

    let blank = Stack::of(ID).unwrap();
    let speed = Stack::of(Upgrade::Speed.id()).unwrap();
    let stack = Stack::of(Upgrade::Stack.id()).unwrap();
    for (kind, role, exporter) in [
        ("importer", Role::Importer, false),
        ("exporter", Role::Exporter, true),
    ] {
        for source_edit in [false, true] {
            let mut source = Port::defaults(exporter);
            source.fluid_edit = source_edit;
            source.allowlist = !exporter;
            source.fuzzy = true;
            source.redstone = Redstone::High;
            assert!(
                source
                    .filters
                    .set(2, Some(&Stack::of("minecraft:gold_ingot").unwrap()))
            );
            source.fluid_filters[4] = Some(Resource {
                id: "minecraft:water".into(),
                components: Compound::new(),
            });
            source.upgrades.push(speed.clone());
            if exporter {
                source.scheduling = Scheduling::RoundRobin;
                source.index = 3;
            }

            let mut root = Compound::new();
            source.encode(&mut root).unwrap();
            let before = root.clone();
            let mut card = capture(&format!("refinedstorage:blue_{kind}"), role, &root).unwrap();
            assert_eq!(root, before);
            assert!(!Port::decode(&card.config, exporter).unwrap().fluid_edit);
            let Value::Compound(config) = card.config.get_mut("refinedstorage_port").unwrap()
            else {
                panic!("missing port configuration");
            };
            config.insert("fluid_edit".into(), Value::Byte(i8::from(source_edit)));
            let raw = encode(&blank, card).unwrap();
            let card = decode(&Stack::parse(&raw).unwrap()).unwrap().unwrap();

            let mut target = Port::defaults(exporter);
            target.fluid_edit = !source_edit;
            target.upgrades.push(stack.clone());
            target.encode(&mut root).unwrap();
            let sentinel = Value::String("retain target".into());
            root.insert("synthetic_witness".into(), sentinel.clone());
            let mut offered = 0;
            apply(
                &card,
                &format!("refinedstorage:red_{kind}"),
                role,
                &mut root,
                |desired, install| {
                    offered += 1;
                    assert!(desired.same_item(&speed));
                    if source_edit {
                        assert!(install(desired));
                    }
                },
            )
            .unwrap();
            assert_eq!(offered, 1);
            source.fluid_edit = target.fluid_edit;
            source.upgrades = target.upgrades;
            if source_edit {
                source.upgrades.push(speed.clone());
            }
            let mut expected = Compound::new();
            source.encode(&mut expected).unwrap();
            assert_eq!(
                root.get("refinedstorage_port"),
                expected.get("refinedstorage_port")
            );
            assert_eq!(root.get("synthetic_witness"), Some(&sentinel));
        }
    }
}

#[test]
fn external_and_storage_cards_keep_editor_mode_local_and_typed_policy() {
    use crate::{
        fluid_storage::Resource,
        storage_policy::{Access, Redstone},
    };

    let blank = Stack::of(ID).unwrap();
    let item = Stack::of("minecraft:iron_ingot").unwrap();
    let fluid = Resource {
        id: "minecraft:lava".into(),
        components: Compound::new(),
    };
    for (kind, role, key) in [
        (
            "refinedstorage:external_storage",
            Role::External,
            "refinedstorage_external",
        ),
        (
            "refinedstorage:disk_drive",
            Role::Drive,
            "refinedstorage_storage_policy",
        ),
        (
            "refinedstorage:1k_storage_block",
            Role::Storage,
            "refinedstorage_storage_policy",
        ),
    ] {
        for source_edit in [false, true] {
            let target_edit = !source_edit;
            let mut root = Compound::new();
            let mut target = Compound::new();
            let mut expected = Compound::new();
            if role == Role::External {
                let mut source = External {
                    insert_priority: -3,
                    extract_priority: 7,
                    allowlist: true,
                    fuzzy: true,
                    fluid_edit: source_edit,
                    can_insert: false,
                    can_extract: true,
                    redstone: Redstone::High,
                    ..Default::default()
                };
                assert!(source.filters.set(1, Some(&item)));
                source.fluid_filters[3] = Some(fluid.clone());
                source.encode(&mut root).unwrap();
                External {
                    fluid_edit: target_edit,
                    ..Default::default()
                }
                .encode(&mut target)
                .unwrap();
                source.fluid_edit = target_edit;
                source.encode(&mut expected).unwrap();
            } else {
                let mut source = Policy::decode(&Compound::new()).unwrap();
                source.insert_priority = -3;
                source.extract_priority = 7;
                source.access = Access::Extract;
                source.redstone = Redstone::High;
                source.allowlist = true;
                source.fuzzy = true;
                source.void_excess = true;
                source.fluid_edit = source_edit;
                assert!(source.filters.set(1, Some(&item)));
                source.fluid_filters[3] = Some(fluid.clone());
                source.encode(&mut root).unwrap();
                let mut prior = Policy::decode(&Compound::new()).unwrap();
                prior.fluid_edit = target_edit;
                prior.encode(&mut target).unwrap();
                source.fluid_edit = target_edit;
                source.encode(&mut expected).unwrap();
            }
            let before = root.clone();
            let mut card = capture(kind, role, &root).unwrap();
            assert_eq!(root, before);
            let Value::Compound(config) = card.config.get_mut(key).unwrap() else {
                panic!("missing storage configuration");
            };
            assert_eq!(config.get("fluid_edit"), Some(&Value::Byte(0)));
            // Existing card data may have the old flag or omit it altogether.
            if source_edit {
                config.insert("fluid_edit".into(), Value::Byte(1));
            } else {
                assert!(config.remove("fluid_edit").is_some());
            }
            let raw = encode(&blank, card).unwrap();
            let card = decode(&Stack::parse(&raw).unwrap()).unwrap().unwrap();

            let sentinel = Value::String("retain target".into());
            target.insert("synthetic_witness".into(), sentinel.clone());
            apply(&card, kind, role, &mut target, |_, _| {
                panic!("no upgrade template")
            })
            .unwrap();
            assert_eq!(target.get(key), expected.get(key));
            assert_eq!(target.get("synthetic_witness"), Some(&sentinel));
        }
    }
}

#[test]
fn placed_portable_cards_copy_only_redstone_and_preserve_exact_owned_image() {
    use crate::disk::{self, Disk, Tier};

    fn root(mode: i32, amount: u32, name: &str, charge: i64) -> Compound {
        let mut disk = Disk::empty(Tier::OneK);
        assert_eq!(
            disk.insert(&Stack::of("minecraft:diamond").unwrap(), amount),
            amount
        );
        Compound::from([
            ("rm".into(), Value::Int(mode)),
            (
                "inv".into(),
                Value::Compound(
                    fastnbt::from_bytes(&disk::cartridge_item(&disk).unwrap()).unwrap(),
                ),
            ),
            ("stored".into(), Value::Long(charge)),
            ("CustomName".into(), Value::String(name.into())),
            ("marker".into(), Value::Int(i32::try_from(amount).unwrap())),
        ])
    }

    let ordinary = "refinedstorage:portable_grid";
    let creative = "refinedstorage:creative_portable_grid";
    let original = root(1, 7, "source", 250);
    for (kind, other) in [(ordinary, creative), (creative, ordinary)] {
        let card = capture_portable(kind, &original).unwrap();
        assert_eq!(card.kind, kind);
        assert_eq!(card.config, Compound::from([("rm".into(), Value::Int(1))]));
        let item = Stack::of(ID).unwrap();
        let carried = Stack::parse(&encode(&item, card).unwrap()).unwrap();
        let card = decode(&carried).unwrap().unwrap();

        let mut target = root(2, 3, "target", 90);
        let before = target.clone();
        assert_eq!(apply_portable(&card, other, &mut target), None);
        assert_eq!(target, before);
        assert_eq!(
            apply_portable(&card, "refinedstorage:grid", &mut target),
            None
        );
        assert_eq!(target, before);

        // Even unrelated extra data in a manually supplied card cannot replace
        // this target's contents, charge or metadata.
        let supplied = Card {
            kind: card.kind.clone(),
            config: original.clone(),
        };
        let mut expected = before;
        expected.insert("rm".into(), Value::Int(1));
        assert_eq!(apply_portable(&card, kind, &mut target), Some(()));
        assert_eq!(target, expected);
        assert_eq!(apply_portable(&supplied, kind, &mut target), Some(()));
        assert_eq!(target, expected);
    }
    assert!(capture_portable("refinedstorage:portable_grid_red", &original).is_none());
}

#[test]
fn placed_portable_card_refuses_invalid_images_and_uses_existing_rm_defaults() {
    let kind = "refinedstorage:portable_grid";
    let default = capture_portable(kind, &Compound::new()).unwrap();
    assert_eq!(
        default.config,
        Compound::from([("rm".into(), Value::Int(0))])
    );
    let original = Compound::from([
        ("rm".into(), Value::Int(2)),
        ("stored".into(), Value::Long(7)),
        ("marker".into(), Value::Int(73)),
    ]);
    for (key, value) in [
        ("rm", Value::Byte(1)),
        ("rm", Value::Int(3)),
        ("rm", Value::Int(256)),
        ("stored", Value::Long(-1)),
        ("stored", Value::Int(7)),
        ("inv", Value::String("invalid".into())),
    ] {
        let mut invalid = original.clone();
        invalid.insert(key.into(), value);
        assert!(capture_portable(kind, &invalid).is_none());
        let before = invalid.clone();
        assert_eq!(apply_portable(&default, kind, &mut invalid), None);
        assert_eq!(invalid, before);
    }
    for mode in [
        Value::Int(-1),
        Value::Int(3),
        Value::Int(256),
        Value::Byte(1),
    ] {
        let mut target = original.clone();
        let invalid = Card {
            kind: kind.into(),
            config: Compound::from([("rm".into(), mode)]),
        };
        assert_eq!(apply_portable(&invalid, kind, &mut target), None);
        assert_eq!(target, original);
    }
    let mut target = original.clone();
    let omitted = Card {
        kind: kind.into(),
        config: Compound::new(),
    };
    assert_eq!(apply_portable(&omitted, kind, &mut target), Some(()));
    let mut expected = original;
    expected.insert("rm".into(), Value::Int(0));
    assert_eq!(target, expected);
}
