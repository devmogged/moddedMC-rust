//! Musket Mod 1.5.4 item catalog and reload-state port.
//!
//! Upstream: ewewukek/mc-musketmod, tag 1.21.1-1.5.4, commit
//! 3b2c268798491182d4da6fdad6a772542d5cfaa4 (MIT). No upstream assets are bundled.
//! Uses the native controlled-projectile ABI for player firing.

mod ballistics;
mod config;
mod equipment;
mod hit_logic;
mod loot;
mod mob_guns;
mod projectiles;
mod reload;
mod reload_inventory;
mod scope;

use std::sync::OnceLock;

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Mod, RegistrationError, Registry,
    container_loot::{self, ContainerLoot},
    enchantments::{self, Enchantments},
    interaction::{
        self, Interaction, InteractionExtension, ItemUse, ItemUseControl, ItemUseResult,
        ItemUseStagePhase,
    },
    items::{self, Item, ItemDefaults, Items},
    lifecycle::{self, Lifecycle},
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

const ID: &str = "musketmod";
const CARTRIDGE: &str = "musketmod:cartridge";
const LOADED: u8 = 1;
// Upstream defaults to three 0.5-second stages.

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
        enchantments.require_tag_rules()?;
        let _ = ENCHANTMENTS.set(enchantments);
        let interaction = interaction::require()?;
        interaction.require_extension(InteractionExtension::ItemUseControl)?;
        interaction.require_extension(InteractionExtension::BlockUse)?;
        let _ = INTERACTION.set(interaction);
        projectiles::start()?;
        reload_inventory::start()?;
        scope::start()?;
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
        for &(path, ..) in GUNS {
            enchantments.add_enchantment_tag_rule(
                registry,
                &format!("musketmod:{path}"),
                "minecraft",
                "musketmod:enchantable/",
                true,
            )?;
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
            .on_item_use_control(registry, use_control)?;
        projectiles::register(registry)?;
        reload_inventory::register(registry)?;
        scope::register(registry)?;
        mob_guns::runtime::register(registry)?;
        LOOT.get()
            .ok_or(RegistrationError::InvalidDefinition)?
            .register_tables(registry, loot::tables)?;
        Ok(())
    }
}

fn use_control(ctx: &mut ItemUse<'_, ItemUseStagePhase>, elapsed: u32) -> ItemUseControl {
    // GunItem.getUseDuration is 72000 ticks. Complete at the current
    // enchantment-adjusted stage boundary, not a timer fixed at START:
    // a live change to the Quick Charge reduction must not truncate a reload.
    let elapsed = elapsed.min(u32::from(u16::MAX)) as u16;
    if ctx.phase == ItemUseStagePhase::Tick && gun(ctx.item).is_some() {
        let ReloadState::Loading(progress) = reload_state(ctx.stack.data().as_deref()) else {
            return ItemUseControl::Stop;
        };
        let quick_charge = ctx
            .stack
            .read()
            .and_then(|bytes| fastnbt::from_bytes::<Value>(&bytes).ok())
            .map_or(0, |nbt| {
                reload::enchantment_level(&nbt, "minecraft:quick_charge")
            });
        let timing = reload::Timing::for_quick_charge(quick_charge);
        if progress.reload_complete(timing, elapsed) {
            finish_reload(ctx, elapsed);
            return ItemUseControl::Stop;
        }
        if let Some(player) = ctx.player
            && let Some(cue) = reload_cue(
                u16::from(progress.stage.max(1)),
                u16::from(timing.stages),
                timing.stage_ticks,
                elapsed,
            )
        {
            projectiles::reload_sound(ctx.world, player, cue);
        }
        return ItemUseControl::Handled;
    }
    match use_item(ctx, elapsed) {
        ItemUseResult::Start(_) => ItemUseControl::Start(
            std::num::NonZeroU32::new(reload::USE_DURATION_TICKS)
                .expect("source use duration is positive"),
        ),
        result => result.into(),
    }
}

fn use_item(ctx: &mut ItemUse<'_, ItemUseStagePhase>, elapsed: u16) -> ItemUseResult {
    let Some((_, _, _, _, two_handed)) = gun(ctx.item) else {
        return ItemUseResult::Pass;
    };
    let Some(player) = ctx.player else {
        return ItemUseResult::Handled;
    };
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
        projectiles::fire(
            ctx.world,
            player,
            &mut ctx.other_hand,
            "musketmod:pistol",
            ctx.creative,
            false,
        );
        return ItemUseResult::Handled;
    }
    match ctx.phase {
        ItemUseStagePhase::Start => {
            if loaded {
                projectiles::fire(
                    ctx.world,
                    player,
                    &mut ctx.stack,
                    ctx.item,
                    ctx.creative,
                    ctx.main_hand,
                );
                return ItemUseResult::Handled;
            }
            let ReloadState::Loading(progress) = state else {
                return ItemUseResult::Handled;
            };
            let item_nbt = ctx
                .stack
                .read()
                .and_then(|bytes| fastnbt::from_bytes::<Value>(&bytes).ok());
            let free = ctx.creative
                || item_nbt
                    .as_ref()
                    .is_some_and(|nbt| reload::enchantment_level(nbt, "minecraft:infinity") > 0);
            let ammo =
                progress.ammo_committed || free || reload_inventory::find(ctx, player).is_some();
            let timing = reload::Timing::for_quick_charge(item_nbt.as_ref().map_or(0, |nbt| {
                reload::enchantment_level(nbt, "minecraft:quick_charge")
            }));
            let Some(progress) = progress.begin(timing, ammo) else {
                ctx.action_bar("A paper cartridge is required to reload.");
                return ItemUseResult::Handled;
            };
            ItemUseResult::Start(progress.remaining_ticks(timing))
        }
        ItemUseStagePhase::Tick => ItemUseResult::Handled,
        ItemUseStagePhase::Finish | ItemUseStagePhase::Release => {
            finish_reload(ctx, elapsed);
            ItemUseResult::Handled
        }
    }
}

fn finish_reload(ctx: &mut ItemUse<'_, ItemUseStagePhase>, elapsed: u16) {
    let Some(player) = ctx.player else { return };
    let ReloadState::Loading(saved_progress) = reload_state(ctx.stack.data().as_deref()) else {
        return;
    };
    let item_nbt = ctx
        .stack
        .read()
        .and_then(|bytes| fastnbt::from_bytes::<Value>(&bytes).ok());
    let free = ctx.creative
        || item_nbt
            .as_ref()
            .is_some_and(|nbt| reload::enchantment_level(nbt, "minecraft:infinity") > 0);
    let timing = reload::Timing::for_quick_charge(item_nbt.as_ref().map_or(0, |nbt| {
        reload::enchantment_level(nbt, "minecraft:quick_charge")
    }));
    // The original start already admitted the use; the first-stage debit must
    // still compare the actual cartridge at completion, even if it moved.
    let Some(progress) = saved_progress.begin(timing, true) else {
        return;
    };
    let reload::Change::Update(next, debit) = progress.release(timing, elapsed) else {
        return;
    };
    if next == saved_progress {
        return;
    }
    let capsule = next.encode();
    let bytes: &[u8] = if next.ready {
        &[LOADED]
    } else if next == reload::Progress::empty() {
        &[]
    } else {
        &capsule
    };
    let saved = if debit && !free {
        let Some(cartridge) = reload_inventory::find(ctx, player) else {
            ctx.action_bar("Reload cancelled: no paper cartridge remains.");
            return;
        };
        reload_inventory::commit(ctx, player, &cartridge, bytes)
    } else {
        ctx.stack.set_data(bytes)
    };
    if !saved {
        ctx.action_bar("Reload failed; the firearm state could not be saved.");
    } else if next.ready {
        projectiles::reload_sound(ctx.world, player, ReloadCue::Ready);
        ctx.action_bar("Loaded");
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
