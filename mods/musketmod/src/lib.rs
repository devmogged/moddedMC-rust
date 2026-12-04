//! Musket Mod 1.5.4 item catalog and reload-state port.
//!
//! Upstream: ewewukek/mc-musketmod, tag 1.21.1-1.5.4, commit
//! 3b2c268798491182d4da6fdad6a772542d5cfaa4 (MIT). No upstream assets are bundled.
//! Uses the native controlled-projectile ABI for player firing.

pub mod ballistics;
pub mod config;
mod equipment;
pub mod hit_logic;
mod loot;
pub mod mob_guns;
mod projectiles;
pub mod reload;

use std::{collections::HashMap, sync::OnceLock};

use fastnbt::{ByteArray, Value};
use moddedmc_api::{
    InterfaceUnavailable, Mod, RegistrationError, Registry,
    container_loot::{self, ContainerLoot},
    enchantments::{self, Enchantments},
    entities::{self, EntitiesExtension, Entity},
    interaction::{
        self, Interaction, InteractionExtension, ItemUse, ItemUseResult, ItemUseStagePhase,
    },
    items::{self, Item, ItemDefaults, Items},
    lifecycle::{self, Lifecycle},
    player_transactions::{self, SlotEdit},
};

static ITEMS: OnceLock<Items> = OnceLock::new();
static DEFAULTS: OnceLock<ItemDefaults> = OnceLock::new();
static INTERACTION: OnceLock<Interaction> = OnceLock::new();
static LOOT: OnceLock<ContainerLoot> = OnceLock::new();
static ENCHANTMENTS: OnceLock<Enchantments> = OnceLock::new();
static LIFECYCLE: OnceLock<Lifecycle> = OnceLock::new();

const GUNS: &[(&str, &str, u16, u16, bool)] = &[
    ("musket", "Musket", 250, 16, true),
    ("musket_with_bayonet", "Musket with Bayonet", 250, 16, true),
    ("musket_with_scope", "Scoped Musket", 150, 16, true),
    ("blunderbuss", "Blunderbuss", 200, 21, true),
    ("pistol", "Flintlock Pistol", 200, 12, false),
];

// Musket Mod 1.5.4's enchantable tags add these items to both admission
// predicates. Empty tags add nothing; vanilla admission remains independent.
const ENCHANTMENT_SUPPORT: &[(&str, &str)] = &[
    (
        "minecraft:bane_of_arthropods",
        "musketmod:musket_with_bayonet",
    ),
    ("minecraft:sharpness", "musketmod:musket_with_bayonet"),
    ("minecraft:smite", "musketmod:musket_with_bayonet"),
    ("minecraft:flame", "musketmod:blunderbuss"),
    ("minecraft:knockback", "musketmod:musket"),
    ("minecraft:knockback", "musketmod:musket_with_scope"),
    ("minecraft:quick_charge", "musketmod:pistol"),
];

const CARTRIDGE: &str = "musketmod:cartridge";
const LOADED: u8 = 1;
// Upstream defaults to three 0.5-second stages.
#[cfg(test)]
const RELOAD_TICKS: u16 = 30;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReloadState {
    Loading(reload::Progress),
    Loaded,
    Corrupt,
}

fn reload_state(bytes: Option<&[u8]>) -> ReloadState {
    match reload::Progress::decode(bytes.unwrap_or_default()) {
        Some(progress) if progress.ready => ReloadState::Loaded,
        Some(progress) => ReloadState::Loading(progress),
        None => ReloadState::Corrupt,
    }
}

/// Reload sound cues from upstream GunItem.java:340-358 (1.5.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReloadCue {
    Insert,
    Ram,
    Cock,
    Ready,
}

fn reload_cue(stage: u16, stages: u16, ticks_per_stage: u16, elapsed: u16) -> Option<ReloadCue> {
    if ticks_per_stage == 0 || elapsed == 0 {
        return None;
    }
    let current = stage.saturating_add(elapsed / ticks_per_stage);
    if current < stages && elapsed == ticks_per_stage / 2 {
        Some(ReloadCue::Insert)
    } else if elapsed.is_multiple_of(ticks_per_stage) {
        if current < stages {
            Some(ReloadCue::Ram)
        } else if current == stages {
            Some(ReloadCue::Cock)
        } else {
            None
        }
    } else {
        None
    }
}

struct MusketMod;

impl Mod for MusketMod {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        config::load();
        let _ = LIFECYCLE.set(lifecycle::require()?.require_config_reload()?);
        let _ = ITEMS.set(items::require()?);
        let _ = DEFAULTS.set(items::require_defaults()?);
        let enchantments = enchantments::require()?;
        enchantments.require_admission()?;
        let _ = ENCHANTMENTS.set(enchantments);
        let interaction = interaction::require()?;
        interaction.require_extension(InteractionExtension::ItemUseStages)?;
        interaction.require_extension(InteractionExtension::BlockUse)?;
        let _ = INTERACTION.set(interaction);
        let entities = entities::require()?;
        entities.require_extension(EntitiesExtension::PlayerInventory)?;
        entities.require_extension(EntitiesExtension::PlayerFlight)?;
        player_transactions::require()?.require_item_use()?;
        projectiles::start()?;
        mob_guns::runtime::start()?;
        let loot = container_loot::require()?;
        loot.require_tables()?;
        let _ = LOOT.set(loot);
        Ok(())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        LIFECYCLE
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?
            .on_config_reload(registry, config::reload)?;
        let items = *ITEMS.get().ok_or(RegistrationError::InvalidDefinition)?;
        let defaults = *DEFAULTS.get().ok_or(RegistrationError::InvalidDefinition)?;
        for (path, name, _, _, _) in GUNS {
            let settings = config::get();
            let durability = match *path {
                "musket_with_scope" => settings.scoped_musket_durability,
                "blunderbuss" => settings.blunderbuss_durability,
                "pistol" => settings.pistol_durability,
                _ => settings.musket_durability,
            };
            let id = format!("musketmod:{path}");
            equipment::register_gun(
                defaults,
                registry,
                &id,
                name,
                durability,
                *path == "musket_with_bayonet",
            )?;
            INTERACTION
                .get()
                .ok_or(RegistrationError::InvalidDefinition)?
                .item_use_animation(
                    registry,
                    &id,
                    reload::Timing::for_quick_charge(0).total_ticks(),
                )?;
        }
        let enchantments = *ENCHANTMENTS
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?;
        for &(enchantment, item) in ENCHANTMENT_SUPPORT {
            enchantments.add_enchantment_support(registry, enchantment, item, true)?;
        }
        items.add_item(
            registry,
            &Item {
                id: CARTRIDGE,
                display_name: "Paper Cartridge",
                carrier: "minecraft:paper",
                model: "minecraft:item/paper",
            },
        )?;
        items.add_item(
            registry,
            &Item {
                id: "musketmod:musket_upgrade_smithing_template",
                display_name: "Musket Upgrade Smithing Template",
                carrier: "minecraft:netherite_upgrade_smithing_template",
                model: "minecraft:item/netherite_upgrade_smithing_template",
            },
        )?;
        INTERACTION
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?
            .on_item_use_stages(registry, use_item)?;
        projectiles::register(registry)?;
        mob_guns::runtime::register(registry)?;
        LOOT.get()
            .ok_or(RegistrationError::InvalidDefinition)?
            .register_tables(registry, loot::tables)?;
        Ok(())
    }
}

fn use_item(ctx: &mut ItemUse<'_, ItemUseStagePhase>, elapsed: u16) -> ItemUseResult {
    let Some((_, _, _, _, two_handed)) = gun(ctx.item) else {
        return ItemUseResult::Pass;
    };
    let Some(player) = ctx.player else {
        return ItemUseResult::Handled;
    };
    if ctx.phase == ItemUseStagePhase::Tick {
        if let ReloadState::Loading(progress) = reload_state(ctx.stack.data().as_deref()) {
            let quick_charge = ctx
                .stack
                .read()
                .and_then(|bytes| fastnbt::from_bytes::<Value>(&bytes).ok())
                .map_or(0, |nbt| {
                    reload::enchantment_level(&nbt, "minecraft:quick_charge")
                });
            let timing = reload::Timing::for_quick_charge(quick_charge);
            if let Some(cue) = reload_cue(
                u16::from(progress.stage.max(1)),
                u16::from(timing.stages),
                timing.stage_ticks,
                elapsed,
            ) {
                projectiles::reload_sound(ctx.world, player, cue);
            }
        }
        return ItemUseResult::Handled;
    }
    if ctx.phase == ItemUseStagePhase::Start
        && !projectiles::can_use(ctx.world, player, ctx.creative)
    {
        return ItemUseResult::Pass;
    }
    // The source allows two pistols, but refuses an offhand pistol paired
    // with any two-handed firearm in the main hand.
    let other_id = ctx.other_hand.read().and_then(|bytes| {
        fastnbt::from_bytes::<Value>(&bytes)
            .ok()
            .and_then(|root| stack_id(&root))
    });
    if let Some(result) =
        hand_use_rejection(ctx.phase, *two_handed, ctx.main_hand, other_id.as_deref())
    {
        return result;
    }
    let state = reload_state(ctx.stack.data().as_deref());
    if state == ReloadState::Corrupt {
        ctx.action_bar("Firearm state is invalid; refusing to overwrite its saved data.");
        return ItemUseResult::Handled;
    }
    let loaded = state == ReloadState::Loaded;
    // Only a one-handed gun permits the offhand pistol to take priority.
    if ctx.phase == ItemUseStagePhase::Start
        && ctx.main_hand
        && !loaded
        && !*two_handed
        && other_id.as_deref() == Some("musketmod:pistol")
        && reload_state(ctx.other_hand.data().as_deref()) == ReloadState::Loaded
    {
        let nbt = ctx
            .other_hand
            .read()
            .and_then(|bytes| fastnbt::from_bytes::<Value>(&bytes).ok());
        let power = nbt
            .as_ref()
            .map_or(0, |v| reload::enchantment_level(v, "minecraft:power"));
        let flame = nbt
            .as_ref()
            .is_some_and(|v| reload::enchantment_level(v, "minecraft:flame") > 0);
        projectiles::fire(
            ctx.world,
            player,
            &mut ctx.other_hand,
            "musketmod:pistol",
            power,
            flame,
            ctx.creative,
        );
        return ItemUseResult::Handled;
    }
    let item_nbt = ctx
        .stack
        .read()
        .and_then(|bytes| fastnbt::from_bytes::<Value>(&bytes).ok());
    let infinity = item_nbt
        .as_ref()
        .is_some_and(|nbt| reload::enchantment_level(nbt, "minecraft:infinity") > 0);
    let quick_charge = item_nbt.as_ref().map_or(0, |nbt| {
        reload::enchantment_level(nbt, "minecraft:quick_charge")
    });
    let free = ctx.creative || infinity;
    let cartridge = if free
        || (ctx.phase != ItemUseStagePhase::Start
            && matches!(state, ReloadState::Loading(progress) if progress.ammo_committed))
    {
        None
    } else {
        find_cartridge(player)
    };
    let ammo = free || cartridge.is_some();
    let timing = reload::Timing::for_quick_charge(quick_charge);
    match ctx.phase {
        ItemUseStagePhase::Start => {
            if loaded {
                let power = item_nbt
                    .as_ref()
                    .map_or(0, |v| reload::enchantment_level(v, "minecraft:power"));
                let flame = item_nbt
                    .as_ref()
                    .is_some_and(|v| reload::enchantment_level(v, "minecraft:flame") > 0);
                projectiles::fire(
                    ctx.world,
                    player,
                    &mut ctx.stack,
                    ctx.item,
                    power,
                    flame,
                    ctx.creative,
                );
                return ItemUseResult::Handled;
            }
            let ReloadState::Loading(progress) = state else {
                return ItemUseResult::Handled;
            };
            let Some(progress) = progress.begin(timing, ammo) else {
                ctx.action_bar("Carry a paper cartridge to reload.");
                return ItemUseResult::Handled;
            };
            ItemUseResult::Start(progress.remaining_ticks(timing))
        }
        ItemUseStagePhase::Tick => ItemUseResult::Handled,
        ItemUseStagePhase::Finish | ItemUseStagePhase::Release => {
            let ReloadState::Loading(progress) = state else {
                return ItemUseResult::Handled;
            };
            let Some(progress) = progress.begin(timing, ammo) else {
                ctx.action_bar("Reload cancelled: no cartridge is available.");
                return ItemUseResult::Handled;
            };
            let reload::Change::Update(next, debit) = progress.release(timing, elapsed) else {
                return ItemUseResult::Handled;
            };
            if next == reload::Progress::empty() || next == progress {
                return ItemUseResult::Handled;
            }
            if debit && !ammo {
                return ItemUseResult::Handled;
            }
            let capsule = next.encode();
            let bytes = if next.ready { &[LOADED][..] } else { &capsule };
            let saved = if debit && !free {
                cartridge.is_some_and(|cartridge| commit_cartridge(ctx, player, bytes, cartridge))
            } else {
                ctx.stack.set_data(bytes)
            };
            if !saved {
                ctx.action_bar("Reload failed; the firearm state could not be saved.");
            } else if next.ready {
                projectiles::reload_sound(ctx.world, player, ReloadCue::Ready);
                ctx.action_bar("Loaded");
            }
            ItemUseResult::Handled
        }
    }
}

#[cfg(test)]
#[test]
fn cartridge_priority_and_exact_debit() {
    let slots: Vec<_> = cartridge_slots(8).collect();
    assert_eq!(&slots[..4], &[40, 8, 0, 1]);
    assert_eq!(slots.iter().filter(|&&slot| slot == 8).count(), 1);
    let stack = HashMap::from([
        ("id".to_owned(), Value::String(CARTRIDGE.to_owned())),
        ("count".to_owned(), Value::Int(2)),
        (
            "components".to_owned(),
            Value::Compound(HashMap::from([(
                "minecraft:custom_data".to_owned(),
                Value::Compound(HashMap::from([("marker".to_owned(), Value::Int(17))])),
            )])),
        ),
    ]);
    let after = debit_cartridge(&fastnbt::to_bytes(&stack).unwrap()).unwrap();
    let after_stack: HashMap<String, Value> = fastnbt::from_bytes(&after).unwrap();
    assert_eq!(after_stack.get("count"), Some(&Value::Int(1)));
    assert_eq!(after_stack.get("components"), stack.get("components"));
    assert_eq!(debit_cartridge(&after), Some(Vec::new()));
}

fn cartridge_slots(selected: u32) -> impl Iterator<Item = u32> {
    [40, selected]
        .into_iter()
        .chain((0..36).filter(move |slot| *slot != selected))
}

fn find_cartridge(player: Entity<'_>) -> Option<(u32, Vec<u8>)> {
    cartridge_slots(player.player_selected_slot()?).find_map(|slot| {
        (player.player_inventory_item(slot)?.as_str() == CARTRIDGE)
            .then(|| player.player_inventory_stack(slot))
            .flatten()
            .map(|stack| (slot, stack))
    })
}

fn commit_cartridge(
    ctx: &ItemUse<'_, ItemUseStagePhase>,
    player: Entity<'_>,
    data: &[u8],
    (ammo_slot, ammo): (u32, Vec<u8>),
) -> bool {
    let slot = if ctx.main_hand {
        player.player_selected_slot()
    } else {
        Some(40)
    };
    let (Some(slot), Some(before), Ok(tx)) =
        (slot, ctx.stack.read(), player_transactions::require())
    else {
        return false;
    };
    let (Some(gun), Some(after)) = (
        fastnbt::from_bytes(&before)
            .ok()
            .and_then(|saved| with_reload_data(saved, data)),
        debit_cartridge(&ammo),
    ) else {
        return false;
    };
    tx.compare_item_use(
        ctx.world,
        player,
        &[
            SlotEdit {
                slot,
                expected: &before,
                replacement: &gun,
            },
            SlotEdit {
                slot: ammo_slot,
                expected: &ammo,
                replacement: &after,
            },
        ],
    )
}

fn debit_cartridge(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut stack: HashMap<String, Value> = fastnbt::from_bytes(bytes).ok()?;
    if !matches!(stack.get("id"), Some(Value::String(id)) if id == CARTRIDGE) {
        return None;
    }
    match stack.get_mut("count") {
        Some(Value::Int(1)) | None => Some(Vec::new()),
        Some(Value::Int(count)) if *count > 1 => {
            *count -= 1;
            fastnbt::to_bytes(&stack).ok()
        }
        _ => None,
    }
}

// GunItem.java:83-95,159-163: an unusable hand passes the interaction.
fn hand_use_rejection(
    phase: ItemUseStagePhase,
    two_handed: bool,
    main_hand: bool,
    other_id: Option<&str>,
) -> Option<ItemUseResult> {
    if main_hand {
        return None;
    }
    if phase == ItemUseStagePhase::Start {
        if two_handed || other_id.and_then(gun).is_some_and(|entry| entry.4) {
            return Some(ItemUseResult::Pass);
        }
    } else if two_handed {
        return Some(ItemUseResult::Handled);
    }
    None
}

fn gun(id: &str) -> Option<&'static (&'static str, &'static str, u16, u16, bool)> {
    let path = id.strip_prefix("musketmod:")?;
    GUNS.iter().find(|entry| entry.0 == path)
}

fn with_reload_data(mut saved: Value, bytes: &[u8]) -> Option<Vec<u8>> {
    let Value::Compound(stack) = &mut saved else {
        return None;
    };
    let Value::Compound(components) = stack
        .entry("components".into())
        .or_insert_with(|| Value::Compound(HashMap::new()))
    else {
        return None;
    };
    let Value::Compound(data) = components
        .entry("minecraft:custom_data".into())
        .or_insert_with(|| Value::Compound(HashMap::new()))
    else {
        return None;
    };
    if bytes.is_empty() {
        data.remove("moddedmc:data");
        if data.is_empty() {
            components.remove("minecraft:custom_data");
        }
        if components.is_empty() {
            stack.remove("components");
        }
    } else {
        data.insert(
            "moddedmc:data".into(),
            Value::ByteArray(ByteArray::new(
                bytes.iter().map(|byte| byte.cast_signed()).collect(),
            )),
        );
    }
    fastnbt::to_bytes(&saved).ok()
}

fn stack_id(value: &Value) -> Option<String> {
    let Value::Compound(root) = value else {
        return None;
    };
    match root.get("id")? {
        Value::String(id) => Some(id.clone()),
        _ => None,
    }
}

moddedmc_api::export_mod!(MusketMod);

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn reload_cues_follow_source_stage_boundaries() {
        // GunItem.java:340-358: half of the first active stage, then completed
        // stages before the final ready sound (which is emitted on commit).
        let cues = |stage, stages, ticks, duration| {
            (0..=duration)
                .filter_map(|elapsed| {
                    reload_cue(stage, stages, ticks, elapsed).map(|cue| (elapsed, cue))
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            cues(1, 3, 10, 30),
            [
                (5, ReloadCue::Insert),
                (10, ReloadCue::Ram),
                (20, ReloadCue::Cock)
            ]
        );
        assert_eq!(
            cues(2, 3, 10, 20),
            [(5, ReloadCue::Insert), (10, ReloadCue::Cock)]
        );
        assert!(cues(3, 3, 10, 10).is_empty());
        assert_eq!(
            cues(1, 2, 7, 14),
            [(3, ReloadCue::Insert), (7, ReloadCue::Cock)]
        );
        assert!(cues(1, 3, 10, 4).is_empty());
    }

    #[test]
    fn registered_enchantment_support_matches_source_tags() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/data/musketmod/tags/item/enchantable");
        let mut expected = Vec::new();
        for entry in std::fs::read_dir(root).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_stem().unwrap().to_str().unwrap();
            let tag: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            for item in tag["values"].as_array().unwrap() {
                expected.push((
                    format!("minecraft:{name}"),
                    item.as_str().unwrap().to_owned(),
                ));
            }
        }
        let mut actual: Vec<_> = ENCHANTMENT_SUPPORT
            .iter()
            .map(|&(enchantment, item)| {
                assert!(gun(item).is_some());
                (enchantment.to_owned(), item.to_owned())
            })
            .collect();
        expected.sort();
        actual.sort();
        assert_eq!(actual, expected);
    }

    #[test]
    fn invalid_offhand_gun_use_passes_without_interrupting_active_reload() {
        let start = ItemUseStagePhase::Start;
        assert!(matches!(
            hand_use_rejection(start, true, false, None),
            Some(ItemUseResult::Pass)
        ));
        assert!(matches!(
            hand_use_rejection(start, false, false, Some("musketmod:musket")),
            Some(ItemUseResult::Pass)
        ));
        assert!(hand_use_rejection(start, false, false, Some("musketmod:pistol")).is_none());
        assert!(hand_use_rejection(start, false, false, Some("minecraft:stick")).is_none());
        assert!(hand_use_rejection(start, true, true, None).is_none());
        assert!(
            hand_use_rejection(
                ItemUseStagePhase::Release,
                false,
                false,
                Some("musketmod:musket"),
            )
            .is_none()
        );
    }

    #[test]
    fn recognizes_only_cartridge_item_stacks() {
        let value = Value::Compound(HashMap::from([(
            "id".into(),
            Value::String(CARTRIDGE.into()),
        )]));
        assert_eq!(stack_id(&value).as_deref(), Some(CARTRIDGE));
        let wrong = Value::Compound(HashMap::from([(
            "id".into(),
            Value::String("minecraft:arrow".into()),
        )]));
        assert_eq!(stack_id(&wrong).as_deref(), Some("minecraft:arrow"));
        assert_eq!(stack_id(&Value::String("bad".into())), None);
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn backslot_compatibility_preserves_source_slot_membership() {
        let back: serde_json::Value = serde_json::from_str(include_str!(
            "../resources/data/backslot/tags/item/backslot_items.json"
        ))
        .unwrap();
        let belt: serde_json::Value = serde_json::from_str(include_str!(
            "../resources/data/backslot/tags/item/beltslot_items.json"
        ))
        .unwrap();
        assert_eq!(
            back,
            serde_json::json!({
                "replace": false,
                "values": [
                    "musketmod:musket",
                    "musketmod:musket_with_bayonet",
                    "musketmod:musket_with_scope",
                    "musketmod:blunderbuss"
                ]
            })
        );
        assert_eq!(
            belt,
            serde_json::json!({"replace": false, "values": ["musketmod:pistol"]})
        );
    }

    #[test]
    fn weapon_catalog_preserves_upstream_durability_and_damage() {
        assert_eq!(
            GUNS.iter().find(|v| v.0 == "musket").map(|v| (v.2, v.3)),
            Some((250, 16))
        );
        assert_eq!(
            GUNS.iter()
                .find(|v| v.0 == "blunderbuss")
                .map(|v| (v.2, v.3)),
            Some((200, 21))
        );
        assert_eq!(
            GUNS.iter()
                .find(|v| v.0 == "pistol")
                .map(|v| (v.2, v.3, v.4)),
            Some((200, 12, false))
        );
    }

    #[test]
    fn mainhand_restrictions_and_weapon_lookup() {
        assert_eq!(gun("musketmod:musket").map(|gun| gun.4), Some(true));
        assert_eq!(gun("musketmod:pistol").map(|gun| gun.4), Some(false));
        assert!(gun("minecraft:crossbow").is_none());
        assert!(gun("musketmod:cartridge").is_none());
    }

    #[test]
    fn default_duration_agrees_with_source_three_stages() {
        assert_eq!(
            reload::Timing::for_quick_charge(0).total_ticks(),
            RELOAD_TICKS
        );
    }

    #[test]
    fn corrupt_saved_gun_bytes_never_become_empty_or_spend_cartridges() {
        assert_eq!(
            reload_state(None),
            ReloadState::Loading(reload::Progress::empty())
        );
        assert_eq!(
            reload_state(Some(&[])),
            ReloadState::Loading(reload::Progress::empty())
        );
        assert_eq!(reload_state(Some(&[1])), ReloadState::Loaded);
        for bad in [&[0u8][..], &[1, 1], &[2], &[255]] {
            assert_eq!(reload_state(Some(bad)), ReloadState::Corrupt);
        }
    }
}
